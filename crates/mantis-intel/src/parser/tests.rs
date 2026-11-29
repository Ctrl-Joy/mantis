use super::parse_file;
use mantis_core::{ParsedFile, Symbol, SymbolKind};

fn sym<'a>(f: &'a ParsedFile, id: &str) -> &'a Symbol {
    f.symbols
        .iter()
        .find(|s| s.id == id)
        .unwrap_or_else(|| panic!("{id} not found; have {:?}", f.symbols.iter().map(|s| &s.id).collect::<Vec<_>>()))
}

fn calls(f: &ParsedFile) -> Vec<(String, Option<String>, u32)> {
    f.calls.iter().map(|c| (c.callee_name.clone(), c.caller.clone(), c.line)).collect()
}

fn imports(f: &ParsedFile) -> Vec<&str> {
    f.imports.iter().map(|i| i.raw.as_str()).collect()
}

#[test]
fn rust_symbols_calls_imports() {
    let src = r#"use crate::{config::Settings, db::Pool as P};
use std::collections::HashMap;
mod helpers;

/// Maximum connections.
pub const MAX: usize = 8;

/// A connection pool.
///
/// Thread safe.
#[derive(Debug)]
pub struct Pool {
    size: usize,
}

pub enum Mode { A, B }

pub trait Store {
    fn get(&self, k: &str) -> Option<String>;
}

impl Pool {
    /// Create a pool.
    pub fn new(size: usize) -> Self {
        let s = Settings::load();
        helpers::init(s);
        Pool { size }
    }

    fn grow(&mut self) {
        self.size = compute(self.size);
    }
}

impl Store for Pool {
    fn get(&self, k: &str) -> Option<String> {
        lookup::<String>(k)
    }
}

type Map = HashMap<String, String>;

fn compute(n: usize) -> usize { n * 2 }

#[cfg(test)]
mod tests {
    #[test]
    fn it_works() { super::compute(1); }
}
"#;
    let f = parse_file("src/db.rs", src);
    assert_eq!(f.parse_errors, 0);
    assert_eq!(f.line_count, 49);
    assert_eq!(imports(&f), vec!["crate::config::Settings", "crate::db::Pool", "std::collections::HashMap", "mod helpers"]);

    let max = sym(&f, "src/db.rs::MAX");
    assert_eq!(max.kind, SymbolKind::Constant);
    assert_eq!(max.doc.as_deref(), Some("Maximum connections."));
    assert!(max.exported);

    let pool = sym(&f, "src/db.rs::Pool");
    assert_eq!(pool.kind, SymbolKind::Struct);
    assert_eq!(pool.doc.as_deref(), Some("A connection pool.\n\nThread safe."));
    assert_eq!(pool.signature.as_deref(), Some("pub struct Pool"));
    assert_eq!((pool.location.lines.start, pool.location.lines.end), (12, 14));

    let new = sym(&f, "src/db.rs::Pool::new");
    assert_eq!(new.kind, SymbolKind::Method);
    assert_eq!(new.qualified_name, "Pool::new");
    assert_eq!(new.parent.as_deref(), Some("src/db.rs::impl Pool"));
    assert_eq!(new.signature.as_deref(), Some("pub fn new(size: usize) -> Self"));
    assert_eq!(new.doc.as_deref(), Some("Create a pool."));
    assert!(new.exported);
    assert_eq!((new.location.lines.start, new.location.lines.end), (24, 28));

    assert!(!sym(&f, "src/db.rs::Pool::grow").exported);
    // Trait impl method gets a distinct id and is public via the trait.
    let get_impl = sym(&f, "src/db.rs::Pool::get");
    assert!(get_impl.exported);
    assert_eq!(get_impl.parent.as_deref(), Some("src/db.rs::impl Store for Pool"));
    assert_eq!(sym(&f, "src/db.rs::Store::get").kind, SymbolKind::Method);
    assert_eq!(sym(&f, "src/db.rs::Store").kind, SymbolKind::Trait);
    assert_eq!(sym(&f, "src/db.rs::Mode").kind, SymbolKind::Enum);
    assert_eq!(sym(&f, "src/db.rs::Map").kind, SymbolKind::TypeAlias);
    assert_eq!(sym(&f, "src/db.rs::compute").kind, SymbolKind::Function);
    assert_eq!(sym(&f, "src/db.rs::tests").kind, SymbolKind::Module);
    assert_eq!(sym(&f, "src/db.rs::tests::it_works").kind, SymbolKind::Function);

    let c = calls(&f);
    assert!(c.contains(&("load".into(), Some("src/db.rs::Pool::new".into()), 25)), "{c:?}");
    assert!(c.contains(&("init".into(), Some("src/db.rs::Pool::new".into()), 26)));
    assert!(c.contains(&("compute".into(), Some("src/db.rs::Pool::grow".into()), 31)));
    assert!(c.contains(&("lookup".into(), Some("src/db.rs::Pool::get".into()), 37)));
    assert!(c.contains(&("compute".into(), Some("src/db.rs::tests::it_works".into()), 48)));
}

#[test]
fn python_symbols_calls_imports() {
    let src = r#"import os.path
import json as j
from .models import User
from . import utils
from ..core.db import session

MAX_RETRIES = 3
_private = 1

class UserService(BaseService):
    """Manages users."""

    TIMEOUT = 5

    def __init__(self, repo):
        self.repo = repo

    @cached
    def find(self, user_id):
        """Find a user by id."""
        row = self.repo.get(user_id)
        return User.from_row(row)

    def _helper(self):
        def inner():
            return utils.clean()
        return inner()


def main():
    svc = UserService(session())
    print(svc.find(1))
"#;
    let f = parse_file("app/services.py", src);
    assert_eq!(f.parse_errors, 0);
    assert_eq!(imports(&f), vec!["os.path", "json", "from .models import User", "from . import utils", "from ..core.db import session"]);
    let class = sym(&f, "app/services.py::UserService");
    assert_eq!(class.kind, SymbolKind::Class);
    assert_eq!(class.doc.as_deref(), Some("Manages users."));
    assert_eq!(class.signature.as_deref(), Some("class UserService(BaseService)"));
    assert!(class.exported);
    assert_eq!(sym(&f, "app/services.py::MAX_RETRIES").kind, SymbolKind::Constant);
    assert!(!f.symbols.iter().any(|s| s.name == "_private"));
    assert_eq!(sym(&f, "app/services.py::UserService::TIMEOUT").kind, SymbolKind::Constant);
    let find = sym(&f, "app/services.py::UserService::find");
    assert_eq!(find.kind, SymbolKind::Method);
    assert_eq!(find.doc.as_deref(), Some("Find a user by id."));
    assert_eq!(find.signature.as_deref(), Some("def find(self, user_id)"));
    // Range includes the decorator.
    assert_eq!((find.location.lines.start, find.location.lines.end), (18, 22));
    assert!(sym(&f, "app/services.py::UserService::__init__").exported);
    assert!(!sym(&f, "app/services.py::UserService::_helper").exported);
    let inner = sym(&f, "app/services.py::UserService::_helper::inner");
    assert_eq!(inner.kind, SymbolKind::Function);
    assert!(!inner.exported);

    let c = calls(&f);
    assert!(c.contains(&("get".into(), Some("app/services.py::UserService::find".into()), 21)), "{c:?}");
    assert!(c.contains(&("from_row".into(), Some("app/services.py::UserService::find".into()), 22)));
    assert!(c.contains(&("clean".into(), Some("app/services.py::UserService::_helper::inner".into()), 26)));
    assert!(c.contains(&("UserService".into(), Some("app/services.py::main".into()), 31)));
    assert!(c.contains(&("session".into(), Some("app/services.py::main".into()), 31)));
}

#[test]
fn javascript_symbols_calls_imports() {
    let src = r#"import express from 'express';
import { validate } from './validate.js';
const db = require('../db');

export const PORT = 3000;

/** Build the router. */
export function buildRouter(app) {
  app.get('/users', handler);
  return validate(app);
}

const handler = async (req, res) => {
  const users = await db.query('select 1');
  res.json(users);
};

export class UserController extends Base {
  constructor(service) {
    super();
    this.service = service;
  }

  async list() {
    return this.service.findAll();
  }

  #secret() {}
}
"#;
    let f = parse_file("src/routes.js", src);
    assert_eq!(f.parse_errors, 0);
    assert_eq!(imports(&f), vec!["express", "./validate.js", "../db"]);
    let port = sym(&f, "src/routes.js::PORT");
    assert_eq!(port.kind, SymbolKind::Constant);
    assert!(port.exported);
    let br = sym(&f, "src/routes.js::buildRouter");
    assert_eq!(br.kind, SymbolKind::Function);
    assert!(br.exported);
    assert_eq!(br.doc.as_deref(), Some("Build the router."));
    assert_eq!(br.signature.as_deref(), Some("function buildRouter(app)"));
    assert_eq!((br.location.lines.start, br.location.lines.end), (8, 11));
    let h = sym(&f, "src/routes.js::handler");
    assert_eq!(h.kind, SymbolKind::Function);
    assert!(!h.exported);
    assert_eq!(h.signature.as_deref(), Some("const handler = async (req, res)"));
    assert_eq!((h.location.lines.start, h.location.lines.end), (13, 16));
    assert!(!f.symbols.iter().any(|s| s.name == "db"), "require() binding is not a constant");
    let ctl = sym(&f, "src/routes.js::UserController");
    assert_eq!(ctl.kind, SymbolKind::Class);
    assert!(ctl.exported);
    assert!(sym(&f, "src/routes.js::UserController::list").exported);
    assert!(!sym(&f, "src/routes.js::UserController::#secret").exported);

    let c = calls(&f);
    assert!(c.contains(&("get".into(), Some("src/routes.js::buildRouter".into()), 9)), "{c:?}");
    assert!(c.contains(&("validate".into(), Some("src/routes.js::buildRouter".into()), 10)));
    assert!(c.contains(&("query".into(), Some("src/routes.js::handler".into()), 14)));
    assert!(c.contains(&("findAll".into(), Some("src/routes.js::UserController::list".into()), 25)));
    assert!(!c.iter().any(|(n, _, _)| n == "require"));
}

#[test]
fn typescript_symbols_calls_imports() {
    let src = r#"import { Injectable } from '@nestjs/common';
import type { User } from '../models/user';
export * from './types';

/** User shape. */
export interface Repo<T> {
  find(id: string): Promise<T | null>;
}

export type UserId = string;

export enum Role { Admin, Member }

@Injectable()
export class UserService implements Repo<User> {
  private cache = new Map<string, User>();

  constructor(private readonly http: HttpClient) {}

  async find(id: string): Promise<User | null> {
    const res = await this.http.get<User>(`/users/${id}`);
    return normalize(res);
  }

  private evict(id: string): void {
    this.cache.delete(id);
  }
}

export const toId = (u: User): UserId => u.id;

namespace Internal {
  export function helper() { return 1; }
}
"#;
    let f = parse_file("src/user.service.ts", src);
    assert_eq!(f.parse_errors, 0);
    assert_eq!(imports(&f), vec!["@nestjs/common", "../models/user", "./types"]);
    let repo = sym(&f, "src/user.service.ts::Repo");
    assert_eq!(repo.kind, SymbolKind::Interface);
    assert_eq!(repo.doc.as_deref(), Some("User shape."));
    assert!(repo.exported);
    assert_eq!(sym(&f, "src/user.service.ts::Repo::find").kind, SymbolKind::Method);
    assert_eq!(sym(&f, "src/user.service.ts::UserId").kind, SymbolKind::TypeAlias);
    assert_eq!(sym(&f, "src/user.service.ts::Role").kind, SymbolKind::Enum);
    let svc = sym(&f, "src/user.service.ts::UserService");
    assert_eq!(svc.kind, SymbolKind::Class);
    assert!(svc.exported);
    let find = sym(&f, "src/user.service.ts::UserService::find");
    assert!(find.exported);
    assert_eq!(find.signature.as_deref(), Some("async find(id: string): Promise<User | null>"));
    assert!(!sym(&f, "src/user.service.ts::UserService::evict").exported);
    let to_id = sym(&f, "src/user.service.ts::toId");
    assert_eq!(to_id.kind, SymbolKind::Function);
    assert!(to_id.exported);
    assert_eq!(sym(&f, "src/user.service.ts::Internal").kind, SymbolKind::Module);
    assert_eq!(sym(&f, "src/user.service.ts::Internal::helper").kind, SymbolKind::Function);

    let c = calls(&f);
    assert!(c.contains(&("get".into(), Some("src/user.service.ts::UserService::find".into()), 21)), "{c:?}");
    assert!(c.contains(&("normalize".into(), Some("src/user.service.ts::UserService::find".into()), 22)));
    assert!(c.contains(&("delete".into(), Some("src/user.service.ts::UserService::evict".into()), 26)));
    assert!(c.contains(&("Map".into(), Some("src/user.service.ts::UserService".into()), 16)));
}

#[test]
fn tsx_component() {
    let src = r#"import React, { useState } from 'react';
import { Button } from './Button';

type Props = { title: string };

export default function Panel({ title }: Props) {
  const [open, setOpen] = useState(false);
  return <div onClick={() => setOpen(!open)}><Button label={title} /></div>;
}

export const Small = (p: Props) => <span>{format(p.title)}</span>;
"#;
    let f = parse_file("web/src/Panel.tsx", src);
    assert_eq!(f.parse_errors, 0);
    assert_eq!(imports(&f), vec!["react", "./Button"]);
    let panel = sym(&f, "web/src/Panel.tsx::Panel");
    assert!(panel.exported);
    assert_eq!(panel.kind, SymbolKind::Function);
    assert_eq!(sym(&f, "web/src/Panel.tsx::Props").kind, SymbolKind::TypeAlias);
    assert!(sym(&f, "web/src/Panel.tsx::Small").exported);
    let c = calls(&f);
    assert!(c.contains(&("useState".into(), Some("web/src/Panel.tsx::Panel".into()), 7)), "{c:?}");
    assert!(c.contains(&("setOpen".into(), Some("web/src/Panel.tsx::Panel".into()), 8)));
    assert!(c.contains(&("format".into(), Some("web/src/Panel.tsx::Small".into()), 11)));
}

#[test]
fn go_symbols_calls_imports() {
    let src = r#"package server

import (
	"fmt"
	"net/http"

	"github.com/acme/app/internal/store"
)

// DefaultPort is the listen port.
const DefaultPort = 8080

const (
	a, b = 1, 2
)

// Server serves HTTP.
type Server struct {
	store *store.Store
}

type Handler interface {
	Serve(w http.ResponseWriter)
}

// Start starts the server.
func (s *Server) Start() error {
	fmt.Println("starting")
	return http.ListenAndServe(addr(DefaultPort), nil)
}

func addr(p int) string {
	return fmt.Sprintf(":%d", p)
}

func newServer() *Server { return &Server{store: store.New()} }
"#;
    let f = parse_file("internal/server/server.go", src);
    assert_eq!(f.parse_errors, 0);
    assert_eq!(imports(&f), vec!["fmt", "net/http", "github.com/acme/app/internal/store"]);
    let p = "internal/server/server.go";
    let dp = sym(&f, &format!("{p}::DefaultPort"));
    assert_eq!(dp.kind, SymbolKind::Constant);
    assert_eq!(dp.doc.as_deref(), Some("DefaultPort is the listen port."));
    assert!(dp.exported);
    assert!(!sym(&f, &format!("{p}::a")).exported);
    assert_eq!(sym(&f, &format!("{p}::b")).kind, SymbolKind::Constant);
    let server = sym(&f, &format!("{p}::Server"));
    assert_eq!(server.kind, SymbolKind::Struct);
    assert_eq!(server.doc.as_deref(), Some("Server serves HTTP."));
    assert_eq!(sym(&f, &format!("{p}::Handler")).kind, SymbolKind::Interface);
    let start = sym(&f, &format!("{p}::Server::Start"));
    assert_eq!(start.kind, SymbolKind::Method);
    assert_eq!(start.parent.as_deref(), Some(format!("{p}::Server").as_str()));
    assert_eq!(start.signature.as_deref(), Some("func (s *Server) Start() error"));
    assert_eq!(start.doc.as_deref(), Some("Start starts the server."));
    assert!(start.exported);
    assert!(!sym(&f, &format!("{p}::addr")).exported);

    let c = calls(&f);
    let s = Some(format!("{p}::Server::Start"));
    assert!(c.contains(&("Println".into(), s.clone(), 28)), "{c:?}");
    assert!(c.contains(&("ListenAndServe".into(), s.clone(), 29)));
    assert!(c.contains(&("addr".into(), s, 29)));
    assert!(c.contains(&("New".into(), Some(format!("{p}::newServer")), 36)));
}

#[test]
fn java_symbols_calls_imports() {
    let src = r#"package com.acme.users;

import java.util.List;
import com.acme.db.Repository;
import static com.acme.util.Strings.trim;

/**
 * Service for users.
 */
public class UserService extends BaseService implements Finder {
    public static final int MAX = 10;
    private final Repository repo;

    public UserService(Repository repo) {
        this.repo = repo;
    }

    /** Find all users. */
    public List<User> findAll() {
        List<User> out = repo.query("users");
        return Collections.unmodifiableList(out);
    }

    private void log(String m) {
        System.out.println(trim(m));
        new Audit(m).record();
    }

    interface Callback { void done(); }
}
"#;
    let f = parse_file("src/main/java/com/acme/users/UserService.java", src);
    assert_eq!(f.parse_errors, 0);
    assert_eq!(imports(&f), vec!["java.util.List", "com.acme.db.Repository", "com.acme.util.Strings.trim"]);
    let p = "src/main/java/com/acme/users/UserService.java";
    let class = sym(&f, &format!("{p}::UserService"));
    assert_eq!(class.kind, SymbolKind::Class);
    assert_eq!(class.doc.as_deref(), Some("Service for users."));
    assert!(class.exported);
    assert_eq!(class.signature.as_deref(), Some("public class UserService extends BaseService implements Finder"));
    assert_eq!(sym(&f, &format!("{p}::UserService::MAX")).kind, SymbolKind::Constant);
    assert!(!f.symbols.iter().any(|s| s.name == "repo"));
    let ctor = sym(&f, &format!("{p}::UserService::UserService"));
    assert_eq!(ctor.kind, SymbolKind::Method);
    let find = sym(&f, &format!("{p}::UserService::findAll"));
    assert_eq!(find.doc.as_deref(), Some("Find all users."));
    assert!(find.exported);
    assert_eq!((find.location.lines.start, find.location.lines.end), (19, 22));
    assert!(!sym(&f, &format!("{p}::UserService::log")).exported);
    assert_eq!(sym(&f, &format!("{p}::UserService::Callback")).kind, SymbolKind::Interface);
    assert!(sym(&f, &format!("{p}::UserService::Callback::done")).exported);

    let c = calls(&f);
    let fa = Some(format!("{p}::UserService::findAll"));
    assert!(c.contains(&("query".into(), fa.clone(), 20)), "{c:?}");
    assert!(c.contains(&("unmodifiableList".into(), fa, 21)));
    let lg = Some(format!("{p}::UserService::log"));
    assert!(c.contains(&("trim".into(), lg.clone(), 25)));
    assert!(c.contains(&("Audit".into(), lg.clone(), 26)));
    assert!(c.contains(&("record".into(), lg, 26)));
}

#[test]
fn malformed_and_unknown_inputs_never_panic() {
    let f = parse_file("src/broken.rs", "pub fn ok() {}\nfn broken( {\n  let x = ;\n}\nstruct");
    assert!(f.parse_errors > 0);
    assert!(f.symbols.iter().any(|s| s.name == "ok"));

    let f = parse_file("README.md", "# Title\nhello\n");
    assert!(f.symbols.is_empty());
    assert_eq!(f.line_count, 2);
    assert_eq!(f.parse_errors, 0);

    for path in ["a.py", "a.js", "a.ts", "a.tsx", "a.go", "A.java", "a.rs"] {
        for src in ["", "\0\0\0", "((((((((((", "}}}}", "\u{feff}é漢字", &"(".repeat(5000)] {
            let _ = parse_file(path, src);
        }
    }
    // Deeply nested input is bounded by MAX_DEPTH, not the stack.
    let deep = format!("fn f() {{ {} }}", "(".repeat(20000) + &")".repeat(20000));
    let _ = parse_file("deep.rs", &deep);
}

#[test]
fn duplicate_names_get_unique_ids() {
    let src = "impl A { fn fmt(&self) {} }\nimpl B for A { fn fmt(&self) {} }\n";
    let f = parse_file("x.rs", src);
    let ids: Vec<&str> = f.symbols.iter().map(|s| s.id.as_str()).collect();
    assert!(ids.contains(&"x.rs::A::fmt"), "{ids:?}");
    assert!(ids.contains(&"x.rs::A::fmt#2"), "{ids:?}");
}

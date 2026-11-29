use super::{
    dto::{self, to_value, with},
    repo_for,
};
use crate::{
    auth::{Auth, Role},
    error::{ApiError, ApiResult, JsonBody, OptJson, RawJson, Q},
    jobs, pipeline, repo_access, review_config,
    state::AppState,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use mantis_core::MantisError;
use mantis_db::{knowledge::NewKnowledgeDoc, pulls::UpsertPullRequest, repos::NewRepo, RepoRow};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;
use validator::Validate;

pub async fn list_repos(State(state): State<AppState>, auth: Auth) -> ApiResult<Json<Value>> {
    Ok(Json(to_value(&state.db.list_repos(auth.org_id()).await?)))
}

#[derive(Deserialize, Validate)]
pub struct CreateRepo {
    #[validate(custom(function = "crate::validation::provider"))]
    provider: String,
    #[validate(length(min = 1, max = 4096))]
    path: Option<String>,
    /// GitHub owner, GitLab namespace (subgroups allowed) or Bitbucket workspace.
    #[validate(length(min = 1, max = 255), custom(function = "crate::validation::scm_owner"))]
    owner: Option<String>,
    #[validate(length(min = 1, max = 100))]
    name: Option<String>,
    /// GitLab / Bitbucket access token; stored encrypted, never returned or logged.
    #[validate(length(min = 1, max = 1024), custom(function = "crate::validation::access_token"))]
    token: Option<String>,
}

pub async fn create_repo(
    State(state): State<AppState>,
    auth: Auth,
    JsonBody(b): JsonBody<CreateRepo>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Role::Member)?;
    let repo = match b.provider.as_str() {
        "local" => {
            let path = b.path.as_deref().ok_or_else(|| ApiError::invalid("`path` is required for provider local"))?;
            let canon = repo_access::validate_local_path(&state.cfg.local_repo_roots, path)?;
            let git = mantis_git::GitRepo::open(&canon)?;
            let default_branch = git.default_branch().unwrap_or_else(|_| "main".into());
            let name = b
                .name
                .clone()
                .unwrap_or_else(|| canon.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "repo".into()));
            let clone_url = canon.to_string_lossy().into_owned();
            if state.db.list_repos(auth.org_id()).await?.iter().any(|r| r.provider == "local" && r.clone_url == clone_url) {
                return Err(ApiError::conflict(format!("{clone_url} is already connected")));
            }
            // owner = parent directory name keeps (provider, owner, name) unique for distinct paths.
            let owner =
                canon.parent().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "local".into());
            state
                .db
                .create_repo(&NewRepo {
                    org_id: auth.org_id(),
                    integration_id: None,
                    provider: "local".into(),
                    owner,
                    name,
                    clone_url,
                    default_branch,
                    external_id: None,
                    private: true,
                })
                .await?
        }
        "github" => {
            let (owner, name) = match (b.owner.as_deref(), b.name.as_deref()) {
                (Some(o), Some(n)) => (o, n),
                _ => return Err(ApiError::invalid("`owner` and `name` are required for provider github")),
            };
            match state.db.find_repo("github", owner, name).await? {
                Some(r) if r.org_id == auth.org_id() => {
                    if r.status == "disabled" {
                        state.db.set_repo_status(r.id, "pending").await?;
                    }
                    r
                }
                Some(_) => return Err(ApiError::conflict(format!("{owner}/{name} is already connected by another MANTIS account"))),
                // Not installed: add a public repository read-only.
                None => add_public_github_repo(&state, &auth, owner, name).await?,
            }
        }
        "gitlab" | "bitbucket" => connect_token_repo(&state, &auth, &b).await?,
        other => return Err(ApiError::invalid(format!("unknown provider '{other}'"))),
    };
    let (job, _) = jobs::enqueue_index(&state, repo.id, None).await?;
    state.db.audit(Some(auth.org_id()), Some(auth.user.id), "repo.connect", Some(&repo.full_name()), None).await?;
    Ok((StatusCode::CREATED, Json(with(to_value(&repo), json!({"index_job": job.id})))))
}

/// Add a public GitHub repository without the App installed: MANTIS clones and
/// indexes it, and reviews of its pull requests (by number) stay in the dashboard.
/// Private repositories need the App, which is the only way to get access to them.
async fn add_public_github_repo(state: &AppState, auth: &Auth, owner: &str, name: &str) -> ApiResult<RepoRow> {
    crate::validation::scm_name(name).map_err(|e| ApiError::invalid(format!("field `name` {}", e.message.unwrap_or_default())))?;
    let gh = repo_access::public_github(state)?;
    let not_public = || {
        ApiError::invalid(format!(
            "{owner}/{name} was not found or is private. To connect a private repository, install the MANTIS GitHub App on it."
        ))
    };
    let meta = gh.get_value(&format!("/repos/{owner}/{name}")).await.map_err(|e| match e {
        MantisError::NotFound(_) | MantisError::Unauthorized(_) | MantisError::Forbidden(_) => not_public(),
        other => ApiError(other),
    })?;
    if meta["private"].as_bool() != Some(false) {
        return Err(not_public());
    }
    let size_mb = meta["size"].as_u64().unwrap_or(0) / 1024;
    if size_mb > state.cfg.github.max_public_repo_mb {
        return Err(ApiError::invalid(format!(
            "{owner}/{name} is about {size_mb} MB, above this server's limit of {} MB for read-only repositories",
            state.cfg.github.max_public_repo_mb
        )));
    }
    // Canonical spelling from GitHub, so a later installation finds the same row.
    let (owner, name) = match meta["full_name"].as_str().and_then(|f| f.split_once('/')) {
        Some((o, n)) => (o.to_string(), n.to_string()),
        None => (owner.to_string(), name.to_string()),
    };
    if let Some(r) = state.db.find_repo("github", &owner, &name).await? {
        return if r.org_id == auth.org_id() {
            Ok(r)
        } else {
            Err(ApiError::conflict(format!("{owner}/{name} is already connected by another MANTIS account")))
        };
    }
    let clone_url =
        meta["clone_url"].as_str().map(String::from).unwrap_or_else(|| format!("{}/{owner}/{name}.git", state.cfg.github.web_base));
    Ok(state
        .db
        .create_repo(&NewRepo {
            org_id: auth.org_id(),
            integration_id: None,
            provider: "github".into(),
            owner,
            name,
            clone_url,
            default_branch: meta["default_branch"].as_str().unwrap_or("main").to_string(),
            external_id: meta["id"].as_i64().map(|i| i.to_string()),
            private: false,
        })
        .await?)
}

/// The signed-in user's public GitHub repositories (and those of their public
/// organizations), for the "Your repositories" list. Private repositories are
/// listed through the App installations instead (see `/integrations`).
pub async fn github_repos(State(state): State<AppState>, auth: Auth) -> ApiResult<Json<Value>> {
    let login = auth.user.login.clone();
    if auth.user.github_id.is_none() {
        return Ok(Json(json!({"login": login, "repositories": []})));
    }
    let gh = repo_access::public_github(&state)?;
    let mut owners = vec![login.clone()];
    if let Ok(orgs) = gh.get_value(&format!("/users/{login}/orgs?per_page=10")).await {
        owners.extend(orgs.as_array().into_iter().flatten().filter_map(|o| o["login"].as_str().map(String::from)).take(5));
    }
    let slug = state.cfg.github.app_slug.clone();
    let mut out = Vec::new();
    for (i, owner) in owners.iter().enumerate() {
        let path = if i == 0 {
            format!("/users/{owner}/repos?type=owner&sort=pushed&per_page=100")
        } else {
            format!("/orgs/{owner}/repos?type=public&sort=pushed&per_page=50")
        };
        let Ok(list) = gh.get_value(&path).await else { continue };
        for r in list.as_array().into_iter().flatten() {
            let (Some(o), Some(n)) = (r["owner"]["login"].as_str(), r["name"].as_str()) else { continue };
            let existing = state.db.find_repo("github", o, n).await?;
            let status = match &existing {
                Some(e) if e.org_id == auth.org_id() => "connected",
                Some(_) => "elsewhere",
                None => "available",
            };
            let install_url = slug.as_ref().map(|s| {
                format!(
                    "{}/apps/{s}/installations/new/permissions?suggested_target_id={}&repository_ids[]={}",
                    state.cfg.github.web_base,
                    r["owner"]["id"].as_i64().unwrap_or_default(),
                    r["id"].as_i64().unwrap_or_default()
                )
            });
            out.push(json!({
                "owner": o, "name": n, "description": r["description"], "private": r["private"].as_bool().unwrap_or(false),
                "fork": r["fork"].as_bool().unwrap_or(false), "language": r["language"], "stars": r["stargazers_count"],
                "pushed_at": r["pushed_at"], "status": status, "repo_id": existing.filter(|e| e.org_id == auth.org_id()).map(|e| e.id),
                "install_url": install_url,
            }));
        }
    }
    Ok(Json(json!({"login": login, "repositories": out})))
}

/// Open pull requests of a GitHub repository, read from GitHub (works for
/// read-only repositories, which get no webhooks).
pub async fn github_pulls(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let repo = repo_for(&state, &auth, id).await?;
    if repo.provider != "github" {
        return Err(ApiError::invalid("only GitHub repositories list pull requests from GitHub"));
    }
    let gh = repo_access::github_provider(&state, &repo).await?;
    let list =
        gh.get_value(&format!("/repos/{}/{}/pulls?state=open&sort=updated&direction=desc&per_page=30", repo.owner, repo.name)).await?;
    let pulls: Vec<Value> = list
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            json!({"number": p["number"], "title": p["title"], "author": p["user"]["login"], "draft": p["draft"],
                   "updated_at": p["updated_at"], "url": p["html_url"]})
        })
        .collect();
    Ok(Json(json!({"read_only": repo.integration_id.is_none(), "pulls": pulls})))
}

#[derive(Deserialize, Validate)]
pub struct ReviewNumberBody {
    #[validate(range(min = 1, max = 10_000_000))]
    number: i32,
}

/// Review a pull request of this repository by number (fetched from GitHub).
/// For read-only repositories this is the way to start a review.
pub async fn review_pull_number(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    JsonBody(b): JsonBody<ReviewNumberBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Role::Member)?;
    let repo = repo_for(&state, &auth, id).await?;
    if repo.provider != "github" {
        return Err(ApiError::invalid("reviews by pull request number are available for GitHub repositories"));
    }
    let (job, _) = jobs::enqueue_review_by_number(&state, repo.id, b.number, "manual", true).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({"job": job.id}))))
}

/// Connect a GitLab / Bitbucket repository with an access token: check the token
/// can read it (and learn its canonical path, default branch and visibility),
/// store the token encrypted on a per-repository integration, upsert the repo.
async fn connect_token_repo(state: &AppState, auth: &Auth, b: &CreateRepo) -> ApiResult<RepoRow> {
    let provider = b.provider.as_str();
    let (Some(owner), Some(name), Some(token)) = (b.owner.as_deref(), b.name.as_deref(), b.token.as_deref()) else {
        return Err(ApiError::invalid(format!("`owner`, `name` and `token` are required for provider {provider}")));
    };
    crate::validation::scm_name(name).map_err(|e| ApiError::invalid(format!("field `name` {}", e.message.unwrap_or_default())))?;
    if provider == "bitbucket" && owner.contains('/') {
        return Err(ApiError::invalid("field `owner` must be a Bitbucket workspace (no '/')"));
    }
    let rref = mantis_integrations::RepoRef::new(owner, name);
    let info = match provider {
        "gitlab" => mantis_integrations::GitLabProvider::new(&state.cfg.gitlab.url, token)?.get_repository(&rref).await,
        _ => mantis_integrations::BitbucketProvider::new(&state.cfg.bitbucket.api_url, token)?.get_repository(&rref).await,
    }
    .map_err(|e| match e {
        MantisError::Unauthorized(_) | MantisError::Forbidden(_) | MantisError::NotFound(_) => {
            ApiError::invalid(format!("{owner}/{name} is not accessible with this token ({e})"))
        }
        other => ApiError(other),
    })?;
    // Canonical path from the provider, so webhook payloads match the stored row.
    let (owner, name) =
        if info.owner.is_empty() || info.name.is_empty() { (owner.to_string(), name.to_string()) } else { (info.owner, info.name) };
    if let Some(r) = state.db.find_repo(provider, &owner, &name).await? {
        if r.org_id != auth.org_id() {
            return Err(ApiError::conflict(format!("{owner}/{name} is connected by another organization")));
        }
    }
    let ext = format!("{owner}/{name}");
    let base = if provider == "gitlab" { &state.cfg.gitlab.url } else { &state.cfg.bitbucket.api_url };
    // Only this organization's own row is updated (checked in the same statement).
    let Some(integration) =
        state.db.upsert_own_integration(auth.org_id(), provider, &ext, Some(&owner), "active", &json!({"base_url": base})).await?
    else {
        return Err(ApiError::conflict(format!("{ext} is connected by another organization")));
    };
    let (ct, nonce) = state.crypto.encrypt(token.as_bytes())?;
    state.db.put_integration_credential(integration.id, auth.org_id(), &repo_access::token_credential_kind(provider), &ct, &nonce).await?;
    Ok(state
        .db
        .upsert_repo(&NewRepo {
            org_id: auth.org_id(),
            integration_id: Some(integration.id),
            provider: provider.into(),
            owner,
            name,
            clone_url: info.clone_url,
            default_branch: info.default_branch,
            external_id: Some(info.external_id),
            private: info.private,
        })
        .await?)
}

pub async fn get_repo(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let repo = repo_for(&state, &auth, id).await?;
    let runs = state.db.list_index_runs(id, 1).await?;
    let effective = review_config::effective(&[&auth.org.settings, &repo.settings])?;
    let learning = state.db.learning_stats(id).await?;
    let suppressed = state.db.suppressed_categories(id).await?;
    let tuning = state.db.feedback_tuning(id).await?;
    Ok(Json(with(
        to_value(&repo),
        json!({"latest_index_run": runs.first(), "effective_settings": effective,
                   "learning": learning, "suppressed_categories": suppressed, "feedback_tuning": tuning}),
    )))
}

pub async fn delete_repo(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    auth.require(Role::Admin)?;
    let repo = repo_for(&state, &auth, id).await?;
    // Token-connected repos own their integration (and its encrypted token). Delete it
    // first: if that fails the repository is still there for a retry, and deleting the
    // integration only clears the repository's reference to it (ON DELETE SET NULL).
    if let (Some(iid), "gitlab" | "bitbucket") = (repo.integration_id, repo.provider.as_str()) {
        state.db.delete_integration(iid).await?;
    }
    state.db.delete_repo(id).await?;
    state.search.remove(id);
    if repo.provider != "local" {
        let _ = tokio::fs::remove_dir_all(repo_access::clone_dir(&state, id)).await;
    }
    state.db.audit(Some(auth.org_id()), Some(auth.user.id), "repo.delete", Some(&repo.full_name()), None).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, Default, Validate)]
pub struct ResetLearningQuery {
    /// `feedback` (default): votes, replies and category counters. `rules`: rules added
    /// with `@mantis remember`. `all`: both.
    #[validate(custom(function = "crate::validation::learning_reset_scope"))]
    scope: Option<String>,
}

/// Forget what MANTIS learned from this repository's feedback. Admin only.
pub async fn reset_learning(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Q(q): Q<ResetLearningQuery>,
) -> ApiResult<Json<Value>> {
    auth.require(Role::Admin)?;
    let repo = repo_for(&state, &auth, id).await?;
    let scope_name = q.scope.as_deref().unwrap_or("feedback");
    let scope = mantis_db::findings::LearningResetScope::parse(scope_name)
        .ok_or_else(|| ApiError::invalid("scope must be 'feedback', 'rules' or 'all'"))?;
    let removed = state.db.reset_learning(id, scope).await?;
    state
        .db
        .audit(
            Some(auth.org_id()),
            Some(auth.user.id),
            "repo.learning_reset",
            Some(&repo.full_name()),
            Some(json!({"scope": scope_name, "removed": removed})),
        )
        .await?;
    Ok(Json(json!({"scope": scope_name, "removed": removed})))
}

pub async fn patch_repo_settings(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    RawJson(b): RawJson,
) -> ApiResult<Json<Value>> {
    auth.require(Role::Admin)?;
    let repo = repo_for(&state, &auth, id).await?;
    let merged = review_config::apply_patch(&repo.settings, &b)?;
    let repo = state.db.update_repo_settings(id, &merged).await?;
    state.db.audit(Some(auth.org_id()), Some(auth.user.id), "repo.settings", Some(&repo.full_name()), Some(b)).await?;
    let effective = review_config::effective(&[&auth.org.settings, &repo.settings])?;
    Ok(Json(with(to_value(&repo), json!({"effective_settings": effective}))))
}

#[derive(Deserialize, Default, Validate)]
pub struct IndexBody {
    #[validate(custom(function = "crate::validation::index_mode"))]
    mode: Option<String>,
}

pub async fn start_index(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    OptJson(body): OptJson<IndexBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Role::Member)?;
    repo_for(&state, &auth, id).await?;
    let mode = body.and_then(|b| b.mode);
    if let Some(m) = &mode {
        if m != "full" && m != "incremental" {
            return Err(ApiError::invalid("mode must be 'full' or 'incremental'"));
        }
    }
    let (job, inserted) = jobs::enqueue_index(&state, id, mode.as_deref()).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({"job": job, "already_queued": !inserted}))))
}

pub async fn index_runs(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    repo_for(&state, &auth, id).await?;
    Ok(Json(to_value(&state.db.list_index_runs(id, 50).await?)))
}

/// Revision to browse: explicit ref, else indexed sha, else default branch head.
fn browse_sha(git: &mantis_git::GitRepo, repo: &RepoRow, r#ref: Option<&str>) -> ApiResult<String> {
    if let Some(r) = r#ref.filter(|r| !r.is_empty()) {
        return Ok(pipeline::resolve_branch(git, r)?);
    }
    if let Some(s) = &repo.last_indexed_sha {
        return Ok(s.clone());
    }
    Ok(pipeline::resolve_branch(git, &repo.default_branch)?)
}

#[derive(Deserialize, Validate)]
pub struct RefQuery {
    #[validate(length(min = 1, max = 255))]
    r#ref: Option<String>,
    #[validate(length(max = 4096))]
    path: Option<String>,
}

pub async fn tree(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>, Q(q): Q<RefQuery>) -> ApiResult<Json<Value>> {
    let repo = repo_for(&state, &auth, id).await?;
    let git = repo_access::open_repo(&state, &repo)?;
    let sha = browse_sha(&git, &repo, q.r#ref.as_deref())?;
    let (g, s) = (git.clone(), sha.clone());
    let entries = tokio::task::spawn_blocking(move || g.list_files(&s)).await.map_err(|e| ApiError::internal(e.to_string()))??;
    let meta: HashMap<String, mantis_db::FileMetaRow> = state.db.list_files(id).await?.into_iter().map(|f| (f.path.clone(), f)).collect();
    let files: Vec<Value> = entries
        .into_iter()
        .map(|e| {
            let m = meta.get(&e.path);
            json!({
                "path": e.path, "size_bytes": e.size,
                "language": m.map(|m| m.language.clone()).unwrap_or_else(|| mantis_core::Language::from_path(&e.path).as_str().into()),
                "indexed": m.is_some(), "line_count": m.map(|m| m.line_count),
            })
        })
        .collect();
    let _ = sha;
    Ok(Json(Value::Array(files)))
}

pub async fn file(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>, Q(q): Q<RefQuery>) -> ApiResult<Json<Value>> {
    let repo = repo_for(&state, &auth, id).await?;
    let path = q.path.clone().ok_or_else(|| ApiError::invalid("`path` is required"))?;
    let git = repo_access::open_repo(&state, &repo)?;
    let sha = browse_sha(&git, &repo, q.r#ref.as_deref())?;
    let bytes = git.read_file(&sha, &path)?.ok_or_else(|| ApiError::not_found(format!("{path} at {sha}")))?;
    let size = bytes.len();
    let (content, binary) = match String::from_utf8(bytes) {
        Ok(s) if !s.contains('\0') => (Some(s), false),
        _ => (None, true),
    };
    let truncated = content.as_ref().is_some_and(|c| c.len() > 2 * 1024 * 1024);
    let content = content.map(|c| if truncated { c.chars().take(2 * 1024 * 1024).collect() } else { c });
    let symbols = state.db.list_symbols(id, None, Some(&path), 2000).await?;
    Ok(Json(json!({
        "path": path, "sha": sha, "size": size, "binary": binary, "truncated": truncated,
        "language": mantis_core::Language::from_path(&path).as_str(), "line_count": content.as_ref().map(|c| c.lines().count()),
        "content": content.unwrap_or_default(), "symbols": symbols,
    })))
}

#[derive(Deserialize, Validate)]
pub struct SymbolsQuery {
    #[validate(length(max = 200))]
    q: Option<String>,
    #[validate(length(max = 4096))]
    path: Option<String>,
    #[validate(range(min = 1, max = 2000))]
    limit: Option<i64>,
}

pub async fn symbols(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>, Q(q): Q<SymbolsQuery>) -> ApiResult<Json<Value>> {
    repo_for(&state, &auth, id).await?;
    let rows = state.db.list_symbols(id, q.q.as_deref(), q.path.as_deref(), q.limit.unwrap_or(200).clamp(1, 2000)).await?;
    let syms: Vec<mantis_core::Symbol> = rows.into_iter().filter_map(|r| r.into_symbol().ok()).collect();
    Ok(Json(to_value(&syms)))
}

#[derive(Deserialize, Validate)]
pub struct GraphQuery {
    #[validate(length(max = 4096))]
    path: Option<String>,
    #[validate(length(max = 1024))]
    symbol: Option<String>,
    #[validate(range(min = 1, max = 10))]
    depth: Option<u32>,
}

const GRAPH_NODE_CAP: usize = 300;

pub async fn graph(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>, Q(q): Q<GraphQuery>) -> ApiResult<Json<Value>> {
    repo_for(&state, &auth, id).await?;
    let depth = q.depth.unwrap_or(1).clamp(1, 3);
    let root = q.symbol.clone().or_else(|| q.path.clone()).unwrap_or_default();
    let mut frontier: Vec<String> = match (&q.symbol, &q.path) {
        (Some(s), _) => vec![s.clone()],
        (None, Some(p)) => {
            let mut v: Vec<String> = state.db.list_symbols(id, None, Some(p), 100).await?.into_iter().map(|s| s.symbol_key).collect();
            v.push(p.clone());
            v
        }
        _ => return Err(ApiError::invalid("`path` or `symbol` is required")),
    };
    let mut seen: HashSet<String> = frontier.iter().cloned().collect();
    let mut edges = Vec::new();
    let mut edge_set = HashSet::new();
    for _ in 0..depth {
        if frontier.is_empty() || seen.len() >= GRAPH_NODE_CAP {
            break;
        }
        let found = state.db.edges_touching(id, &frontier, 2000).await?;
        let mut next = Vec::new();
        for e in found {
            for k in [&e.from_key, &e.to_key] {
                if seen.len() < GRAPH_NODE_CAP && seen.insert(k.clone()) {
                    next.push(k.clone());
                }
            }
            if seen.contains(&e.from_key)
                && seen.contains(&e.to_key)
                && edge_set.insert((e.from_key.clone(), e.to_key.clone(), e.kind.clone()))
            {
                edges.push(e);
            }
        }
        frontier = next;
    }
    let keys: Vec<String> = seen.into_iter().collect();
    let syms = state.db.get_symbols(id, &keys).await?;
    let known: HashSet<&str> = syms.iter().map(|s| s.symbol_key.as_str()).collect();
    let mut nodes: Vec<Value> = syms
        .iter()
        .map(|s| {
            json!({"id": s.symbol_key, "name": s.name, "kind": s.kind, "path": s.path, "line": s.start_line,
                        "qualified_name": s.qualified_name, "signature": s.signature})
        })
        .collect();
    nodes.extend(
        keys.iter()
            .filter(|k| !known.contains(k.as_str()))
            .map(|k| json!({"id": k, "name": k.rsplit('/').next().unwrap_or(k), "kind": "file", "path": k, "line": null})),
    );
    let edges: Vec<mantis_core::Edge> = edges.into_iter().filter_map(|e| e.into_edge().ok()).collect();
    let truncated = nodes.len() >= GRAPH_NODE_CAP;
    Ok(Json(json!({"root": root, "nodes": nodes, "edges": edges, "truncated": truncated})))
}

#[derive(Deserialize, Validate)]
pub struct SearchQuery {
    #[validate(length(min = 1, max = 500))]
    q: String,
    #[validate(range(min = 1, max = 200))]
    limit: Option<usize>,
}

pub async fn search(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>, Q(q): Q<SearchQuery>) -> ApiResult<Json<Value>> {
    let repo = repo_for(&state, &auth, id).await?;
    let limit = q.limit.unwrap_or(30).clamp(1, 200);
    // Results are cached per index revision: a re-index changes the key.
    let key = format!("search:{}:{}:{limit}:{}", repo.id, repo.last_indexed_sha.as_deref().unwrap_or("none"), crate::cache::digest(&q.q));
    if let Some(hit) = state.cache.get_json::<Value>(&key).await {
        return Ok(Json(hit));
    }
    let hits = to_value(&state.search.search(repo.repo_id(), &q.q, limit).await?);
    state.cache.set_json(&key, &hits, std::time::Duration::from_secs(600)).await;
    Ok(Json(hits))
}

pub async fn branches(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let repo = repo_for(&state, &auth, id).await?;
    let git = repo_access::open_repo(&state, &repo)?;
    let list: Vec<Value> = git
        .branches()?
        .into_iter()
        .map(|b| json!({"name": b.name, "sha": b.sha, "is_default": b.name == repo.default_branch, "is_head": b.is_head}))
        .collect();
    Ok(Json(Value::Array(list)))
}

#[derive(Deserialize, Validate)]
pub struct LocalPull {
    #[validate(length(min = 1, max = 255))]
    base: String,
    #[validate(length(min = 1, max = 255))]
    head: String,
    #[validate(length(max = 500))]
    title: Option<String>,
    #[validate(length(max = 65536))]
    body: Option<String>,
}

pub async fn create_local_pull(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    JsonBody(b): JsonBody<LocalPull>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Role::Member)?;
    let repo = repo_for(&state, &auth, id).await?;
    if repo.provider != "local" {
        return Err(ApiError::invalid("local pull requests are only available for provider=local repositories"));
    }
    let git = repo_access::open_repo(&state, &repo)?;
    let base_sha = pipeline::resolve_branch(&git, &b.base).map_err(|_| ApiError::invalid(format!("unknown base branch '{}'", b.base)))?;
    let head_sha = pipeline::resolve_branch(&git, &b.head).map_err(|_| ApiError::invalid(format!("unknown head branch '{}'", b.head)))?;
    if base_sha == head_sha {
        return Err(ApiError::invalid("base and head point to the same commit; nothing to review"));
    }
    let cs = pipeline::review::change_set(&git, &base_sha, &head_sha, &[])?;
    let pr = state
        .db
        .upsert_pull_request(&UpsertPullRequest {
            repo_id: id,
            number: None,
            title: b.title.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| format!("{} → {}", b.head, b.base)),
            body: b.body.unwrap_or_default(),
            author: auth.user.login.clone(),
            base_ref: b.base,
            head_ref: b.head,
            base_sha,
            head_sha,
            state: "open".into(),
            additions: cs.files.iter().map(|f| f.additions as i32).sum(),
            deletions: cs.files.iter().map(|f| f.deletions as i32).sum(),
            changed_files: cs.files.len() as i32,
            ..Default::default()
        })
        .await?;
    let (review, job, _) = jobs::enqueue_review(&state, Some(auth.org_id()), &pr, "manual").await?;
    let body = dto::pull_request(&state, &pr, &repo).await?;
    Ok((StatusCode::CREATED, Json(with(body, json!({"review": review, "job": job.id})))))
}

pub async fn list_knowledge(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    repo_for(&state, &auth, id).await?;
    Ok(Json(to_value(&state.db.list_knowledge(id).await?)))
}

pub async fn get_knowledge(State(state): State<AppState>, auth: Auth, Path((id, slug)): Path<(Uuid, String)>) -> ApiResult<Json<Value>> {
    repo_for(&state, &auth, id).await?;
    Ok(Json(to_value(&state.db.get_knowledge(id, &slug).await?)))
}

#[derive(Deserialize, Validate)]
pub struct PutDoc {
    #[validate(length(min = 1, max = 300))]
    title: Option<String>,
    #[validate(length(max = 1_000_000))]
    content: String,
    #[validate(length(min = 1, max = 32))]
    kind: Option<String>,
}

pub async fn put_knowledge(
    State(state): State<AppState>,
    auth: Auth,
    Path((id, slug)): Path<(Uuid, String)>,
    JsonBody(b): JsonBody<PutDoc>,
) -> ApiResult<Json<Value>> {
    auth.require(Role::Member)?;
    repo_for(&state, &auth, id).await?;
    let existing = state.db.get_knowledge(id, &slug).await.ok();
    let kind = b.kind.or_else(|| existing.as_ref().map(|d| d.kind.clone())).unwrap_or_else(|| "module".into());
    let title = b.title.or_else(|| existing.as_ref().map(|d| d.title.clone())).unwrap_or_else(|| slug.clone());
    let doc = state
        .db
        .upsert_knowledge(
            id,
            &NewKnowledgeDoc { slug, kind, title, content: b.content, generated_by: "user".into(), source_sha: None },
            Some(auth.user.id),
            true,
        )
        .await?;
    Ok(Json(to_value(&doc)))
}

pub async fn rebuild_knowledge(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Role::Member)?;
    repo_for(&state, &auth, id).await?;
    let (job, _) = jobs::enqueue_knowledge(&state, id).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({"job": job}))))
}

/**
 * Deliberately tiny, line-local syntax tinting for the diff viewer.
 * It is not a parser: it recognises comments, strings, numbers, keywords,
 * capitalised type names and call identifiers. Multi-line constructs are
 * tinted only on the lines where they are detectable.
 */
export type TokenKind = "kw" | "str" | "num" | "com" | "fn" | "type" | "plain";
export interface Token {
  kind: TokenKind;
  text: string;
}

const COMMON = ["if", "else", "for", "while", "return", "break", "continue", "true", "false", "null", "in", "as", "import", "from", "class", "new", "try", "catch", "finally", "throw", "switch", "case", "default", "async", "await", "const", "let", "var", "function", "export", "extends", "implements", "interface", "type", "enum", "public", "private", "protected", "static", "this", "super", "yield", "do", "void", "typeof", "instanceof", "of"];
const RUST = ["fn", "let", "mut", "pub", "impl", "struct", "enum", "trait", "use", "mod", "crate", "self", "Self", "match", "loop", "where", "move", "ref", "unsafe", "dyn", "Some", "None", "Ok", "Err", "async", "await", "return", "if", "else", "for", "while", "in", "as", "true", "false", "const", "static", "type", "super"];
const PY = ["def", "class", "import", "from", "as", "return", "if", "elif", "else", "for", "while", "in", "not", "and", "or", "is", "None", "True", "False", "try", "except", "finally", "raise", "with", "lambda", "yield", "pass", "async", "await", "self", "global", "nonlocal"];
const GO = ["func", "package", "import", "var", "const", "type", "struct", "interface", "map", "chan", "go", "defer", "select", "range", "return", "if", "else", "for", "switch", "case", "default", "nil", "true", "false", "err"];

const KW: Record<string, Set<string>> = {
  rust: new Set(RUST),
  python: new Set(PY),
  go: new Set(GO),
  default: new Set(COMMON),
};

function lineCommentPrefix(lang: string): RegExp {
  if (lang === "python" || lang === "shell" || lang === "toml" || lang === "yaml") return /#.*$/y;
  if (lang === "sql") return /--.*$/y;
  return /\/\/.*$|\/\*.*?(\*\/|$)/y;
}

const STR = /"(?:[^"\\]|\\.)*"?|'(?:[^'\\]|\\.)*'?|`(?:[^`\\]|\\.)*`?/y;
const NUM = /\b(?:0x[0-9a-fA-F_]+|\d[\d_]*(?:\.\d+)?(?:e[+-]?\d+)?)[a-z0-9]*\b/y;
const IDENT = /[A-Za-z_$][\w$]*/y;
const WS = /\s+/y;

export function tokenizeLine(line: string, lang: string): Token[] {
  const out: Token[] = [];
  const kw = KW[lang] ?? KW.default!;
  const com = lineCommentPrefix(lang);
  let i = 0;
  const push = (kind: TokenKind, text: string) => {
    const last = out[out.length - 1];
    if (last && last.kind === kind) last.text += text;
    else out.push({ kind, text });
  };
  const at = (re: RegExp): string | null => {
    re.lastIndex = i;
    const m = re.exec(line);
    return m && m.index === i && m[0].length > 0 ? m[0] : null;
  };
  while (i < line.length) {
    let m: string | null;
    if ((m = at(WS))) { push("plain", m); i += m.length; continue; }
    if ((m = at(com))) { push("com", m); i += m.length; continue; }
    // rust lifetimes / char literals: treat 'a as plain
    if (lang === "rust" && line[i] === "'" && /^'[a-z_]\w*(?!')/.test(line.slice(i))) {
      const lt = /^'[a-z_]\w*/.exec(line.slice(i))![0];
      push("type", lt); i += lt.length; continue;
    }
    if ((m = at(STR))) { push("str", m); i += m.length; continue; }
    if ((m = at(NUM))) { push("num", m); i += m.length; continue; }
    if ((m = at(IDENT))) {
      const rest = line.slice(i + m.length);
      if (kw.has(m)) push("kw", m);
      else if (/^\s*(!\s*)?\(/.test(rest)) push("fn", m);
      else if (/^[A-Z][a-z0-9]/.test(m) || /^[A-Z]$/.test(m)) push("type", m);
      else push("plain", m);
      i += m.length;
      continue;
    }
    push("plain", line[i]!);
    i++;
  }
  return out;
}

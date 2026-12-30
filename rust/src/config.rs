//! The home folder, config.toml with its defaults and notes,
//! `config_toml`, and the repo a cwd or project folder names.
//!
//! TOML goes through the `toml` crate (`preserve_order`).

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use indexmap::IndexMap;

use crate::core::json::encode_json_str;
use crate::core::path::{expand_tilde, file_name_str, normalize_path, resolve_path};
use crate::core::refs::{RepoRoots, key_marker, key_segment, root_tail};
use crate::core::text::{format_float, quote_str};
use crate::error::{Base, SmError};

/// Native `home` directory: `home`, else `$SIMPLE_MEMORY_HOME` when non-empty, else `~/.simple-memory`.
pub fn home_dir_for(home: Option<&str>) -> Result<PathBuf, SmError> {
    if let Some(h) = home {
        return expand_tilde(h);
    }
    if let Some(env) = std::env::var_os("SIMPLE_MEMORY_HOME").filter(|v| !v.is_empty()) {
        return expand_tilde(&env.to_string_lossy());
    }
    expand_tilde("~/.simple-memory")
}

/// Native `<home>/memory.db` path.
pub fn db_path_for(home: Option<&str>) -> Result<PathBuf, SmError> {
    Ok(home_dir_for(home)?.join("memory.db"))
}

fn tbl(pairs: Vec<(&str, toml::Value)>) -> toml::Value {
    let mut m = toml::Table::new();
    for (k, v) in pairs {
        m.insert(k.to_string(), v);
    }
    toml::Value::Table(m)
}

fn tstr(v: &str) -> toml::Value {
    toml::Value::String(v.to_string())
}

/// `DEFAULTS` as a native `toml::Value::Table` in canonical section/key order.
pub fn defaults_value() -> toml::Value {
    let int = toml::Value::Integer;
    let float = toml::Value::Float;
    let empty = || toml::Value::Table(toml::Table::new());
    tbl(vec![
        ("repos", tbl(vec![("roots", toml::Value::Array(vec![]))])),
        ("repo_aliases", empty()),
        (
            "prompt_hook",
            tbl(vec![
                ("enabled", toml::Value::Boolean(true)),
                ("model", tstr("haiku")),
                ("timeout", float(8.0)),
                ("limit", int(4)),
                ("claude_bin", tstr("")),
                ("extra_stopwords", toml::Value::Array(vec![])),
                ("local_min_idf", float(crate::service::query::LOCAL_TAU)),
                ("projects", empty()),
            ]),
        ),
        (
            "catch_up",
            tbl(vec![
                ("enabled", toml::Value::Boolean(true)),
                ("interval_minutes", int(10)),
                ("skip_if_env", toml::Value::Array(vec![])),
            ]),
        ),
        (
            "upkeep",
            tbl(vec![
                ("tasklog_roots", toml::Value::Array(vec![])),
                ("handoff_dirs", toml::Value::Array(vec![])),
            ]),
        ),
        (
            "capture",
            tbl(vec![
                // Opt-in: cards send transcript excerpts to Haiku.
                ("enabled", toml::Value::Boolean(false)),
                ("root", tstr("~/.claude/projects")),
                ("agy_root", tstr("~/.gemini/antigravity-cli/brain")),
                ("omp_root", tstr("~/.omp/agent/sessions")),
                ("idle_minutes", int(60)),
                ("since_days", int(14)),
                ("min_prompts", int(5)),
                ("max_per_run", int(5)),
                // live items for sessions in progress; a busy session is carded after this long
                ("live", toml::Value::Boolean(true)),
                ("max_active_hours", toml::Value::Integer(3)),
                ("model", tstr("haiku")),
                ("timeout", float(120.0)),
                ("dialogue_chars", int(30000)),
            ]),
        ),
        (
            "automemory",
            tbl(vec![
                ("enabled", toml::Value::Boolean(true)),
                ("root", tstr("~/.claude/projects")),
            ]),
        ),
        (
            "query",
            tbl(vec![(
                "default_bias",
                toml::Value::Array(
                    crate::core::rank::DEFAULT_BIAS
                        .iter()
                        .map(|v| tstr(v))
                        .collect(),
                ),
            )]),
        ),
        ("scopes", empty()),
        (
            "backup",
            tbl(vec![("interval_hours", int(24)), ("keep", int(7))]),
        ),
    ])
}

/// `NOTES`: the one-line note `config_toml(commented=True)` writes above a section or key.
pub const NOTES: &[(&str, &str)] = &[
    (
        "repos",
        "Folders whose direct children are repos. A Claude Code project folder or session scratchpad whose name \
         encodes a path under a root maps to that child; any other cwd maps to its git repo.",
    ),
    (
        "repos.roots",
        "For example [\"~/code\"]. A root that does not exist holds no repos.",
    ),
    (
        "repo_aliases",
        "Repo name -> the name to store, for example \"my-repo-wt\" = \"my-repo\".",
    ),
    (
        "prompt_hook",
        "Recall on each prompt: a local search finds notes and Haiku picks the ones that fit (claude -p).",
    ),
    (
        "prompt_hook.claude_bin",
        "Path to the claude CLI; empty means the one on PATH.",
    ),
    (
        "prompt_hook.extra_stopwords",
        "Additional lowercase stopwords the prompt hook's local search skips.",
    ),
    (
        "prompt_hook.local_min_idf",
        "Minimum matched-term IDF sum for local prompt-hook fallback recall (0.0 disables).",
    ),
    (
        "prompt_hook.projects",
        "Project codes the search keeps whole and looks up in [scopes], for example ACME = \"Acme, a repository\".",
    ),
    (
        "catch_up",
        "The prompt hook starts `sm import catch-up` in the background at most this often.",
    ),
    (
        "catch_up.skip_if_env",
        "Env var names: when one is set to a value other than \"\" or \"0\", the hook starts no catch-up (SM_SKIP_CATCHUP=1 always does).",
    ),
    (
        "upkeep",
        "Where task logs (<root>/<repo>/docs/tasklog) and handoff files live.",
    ),
    (
        "capture",
        "Session cards for idle Claude Code sessions, agy conversations (agy_root) and OMP sessions (omp_root; \"\" turns either off) with real work and no item (Haiku). Off by default: it sends transcript excerpts to Haiku.",
    ),
    (
        "automemory",
        "Import Claude Code memory files (<root>/<project>/memory/*.md).",
    ),
    (
        "query",
        "Default ranking preferences when `--bias` is omitted (`sm query`, `sm mcp`, `sm hook prompt`).",
    ),
    (
        "query.default_bias",
        "Same values as `--bias`: recency, relevance, any evidence tag, any kind, or scope:<path>.",
    ),
    (
        "backup",
        "Catch-up copies memory.db to backups/ every interval_hours and keeps the newest keep.",
    ),
    (
        "scopes",
        "Paths company, company/client or company/client/project -> matchers for `sm query --in` and `sm stats`: \"repo:<name>\", \
         or a code that stands as a whole word in the same case, for example \"acme/globex\" = [\"repo:globex-web\", \"GLX\"].",
    ),
];

fn note(key: &str) -> Option<&'static str> {
    NOTES.iter().find(|(k, _)| *k == key).map(|(_, n)| *n)
}

// ---------------------------------------------------------------- TOML

fn toml_decode_error(text: &str, err: &toml::de::Error, path: Option<&Path>) -> SmError {
    let raw_what = err.message();
    let (at, line_no) = match err.span() {
        Some(span) if span.start < text.len() => {
            let prefix = &text[..span.start];
            let line = prefix.bytes().filter(|&b| b == b'\n').count() + 1;
            let col = match prefix.rfind('\n') {
                Some(nl) => prefix[nl + 1..].chars().count() + 1,
                None => prefix.chars().count() + 1,
            };
            (format!("line {line}, column {col}"), Some(line))
        }
        _ => ("the end of the file".to_string(), None),
    };
    let dup_header = (raw_what == "duplicate key")
        .then(|| line_no.and_then(|ln| text.lines().nth(ln - 1)))
        .flatten()
        .map(str::trim)
        .and_then(|t| t.strip_prefix('['))
        .filter(|r| !r.starts_with('['))
        .and_then(|r| r.find(']').map(|end| r[..end].trim()));
    let what = match dup_header {
        Some(h) if !h.is_empty() => {
            format!("[{h}] is declared twice; keep one header and put the keys under it")
        }
        _ => raw_what.to_string(),
    };
    let msg = match path {
        Some(p) => format!(
            "{}: {at}: {what}; fix the line, then run sm config",
            p.display()
        ),
        None => format!("{what} (at {at})"),
    };
    SmError::new(Base::Value, "TOMLDecodeError", msg)
}

/// Parse TOML text as a `toml::Value::Table` using the `toml` crate.
#[cfg(test)]
pub(crate) fn toml_loads_value(text: &str) -> Result<toml::Value, SmError> {
    toml::from_str::<toml::Table>(text)
        .map(toml::Value::Table)
        .map_err(|e| toml_decode_error(text, &e, None))
}

/// The path of a home's config.toml and the tables it holds, or None when there is no file. A file
/// that does not parse is an error that names the file, the place and the next step.
fn read_config(home: Option<&str>) -> Result<Option<(PathBuf, toml::Value)>, SmError> {
    let path = home_dir_for(home)?.join("config.toml");
    if !path.is_file() {
        return Ok(None);
    }
    let text = crate::core::path::read_text_strict(&path)?;
    let raw = toml::from_str::<toml::Table>(&text)
        .map(toml::Value::Table)
        .map_err(|e| toml_decode_error(&text, &e, Some(&path)))?;
    Ok(Some((path, raw)))
}

/// Native `load_config`: `defaults_value()`, each section updated by the file's table of that name.
pub fn load_config_value(home: Option<&str>) -> Result<toml::Value, SmError> {
    let mut default = defaults_value();
    let Some((cfg_path, raw)) = read_config(home)? else {
        return Ok(default);
    };
    if let toml::Value::Table(sections) = &mut default {
        for (name, section) in sections.iter_mut() {
            let (Some(toml::Value::Table(over)), toml::Value::Table(base)) =
                (raw.get(name), section)
            else {
                continue;
            };
            for (k, v) in over {
                match base.get_mut(k) {
                    Some(slot @ toml::Value::Array(_))
                        if matches!(v, toml::Value::String(_))
                            && !(name == "query" && k == "default_bias") =>
                    {
                        *slot = toml::Value::Array(vec![v.clone()]);
                    }
                    Some(toml::Value::Array(_))
                        if !matches!(v, toml::Value::Array(_) | toml::Value::String(_)) =>
                    {
                        return Err(SmError::value(format!(
                            "{}: {name}.{k} must be a list, for example []",
                            cfg_path.display()
                        )));
                    }
                    Some(slot) => *slot = v.clone(),
                    None => {
                        base.insert(k.clone(), v.clone());
                    }
                }
            }
        }
    }
    Ok(default)
}

/// Does config.toml itself set `[section] key`? `load_config_value` fills in each default, so
/// only the file tells a value set to the default from one left out.
pub fn config_sets(home: Option<&str>, section: &str, key: &str) -> Result<bool, SmError> {
    Ok(read_config(home)?
        .is_some_and(|(_, raw)| raw.get(section).and_then(|t| t.get(key)).is_some()))
}

/// The warning for a config.toml an older `sm init` wrote: its `[capture]` holds the commented
/// default `# enabled = true` and sets no `enabled`, so its session cards stopped when the
/// default became false.
fn capture_opt_in_line(path: &Path, raw: &toml::Value) -> Result<Option<String>, SmError> {
    if raw.get("capture").and_then(|t| t.get("enabled")).is_some() {
        return Ok(None);
    }
    let text = crate::core::path::read_text_strict(path)?;
    let mut in_capture = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            // a header may carry a comment: `[capture]  # cards`
            in_capture = line
                .split('#')
                .next()
                .is_some_and(|h| h.trim() == "[capture]");
        } else if in_capture && line == "# enabled = true" {
            return Ok(Some(format!(
                "warning: {}: session cards are now off by default (they send transcript \
                 excerpts to Haiku) and this file, from an older sm init, does not set \
                 [capture] enabled: set enabled = true there to keep them, or enabled = false \
                 to drop this warning",
                path.display()
            )));
        }
    }
    Ok(None)
}

/// One warning line per section or key config.toml sets that DEFAULTS does not name, per
/// `[query] default_bias` word that a query would refuse, and for session cards an older
/// config.toml lost to the opt-in default. A table whose default is empty (`[repo_aliases]`,
/// `[scopes]`, `[prompt_hook.projects]`) takes any key.
pub fn unknown_keys(home: Option<&str>) -> Result<Vec<String>, SmError> {
    let Some((path, raw)) = read_config(home)? else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    unknown_in(&raw, &defaults_value(), "", &mut found);
    let mut lines: Vec<String> = found
        .into_iter()
        .map(|what| {
            format!(
                "warning: {}: unknown {what}; sm config prints the keys in effect",
                path.display()
            )
        })
        .collect();
    let words = match raw.get("query").and_then(|q| q.get("default_bias")) {
        Some(toml::Value::String(v)) => v.split(',').map(|w| tstr(w.trim())).collect(),
        Some(toml::Value::Array(items)) => items.clone(),
        _ => Vec::new(),
    };
    for word in words {
        let bias = match &word {
            toml::Value::String(w) => crate::core::rank::parse_bias(w).ok(),
            _ => None,
        };
        match bias {
            // A scope word must name a [scopes] path, as a query resolves it.
            Some(b) => {
                if let Err(e) = crate::service::query::resolve_scope_biases(&raw, &b, &[]) {
                    lines.push(format!(
                        "warning: {}: query.default_bias: {}",
                        path.display(),
                        e.msg
                    ));
                }
            }
            None => lines.push(format!(
                "warning: {}: query.default_bias: {} is not a bias; use {}, or scope:<path>",
                path.display(),
                toml_value_str(&word).unwrap_or_else(|_| word.to_string()),
                crate::core::rank::bias_values().join(", ")
            )),
        }
    }
    lines.extend(capture_opt_in_line(&path, &raw)?);
    Ok(lines)
}

fn unknown_in(set: &toml::Value, known: &toml::Value, prefix: &str, found: &mut Vec<String>) {
    let (toml::Value::Table(set), toml::Value::Table(names)) = (set, known) else {
        return;
    };
    if names.is_empty() {
        return;
    }
    for (k, v) in set {
        let name = format!("{prefix}{k}");
        match names.get(k) {
            Some(default) => unknown_in(v, default, &format!("{name}."), found),
            None if prefix.is_empty() && matches!(v, toml::Value::Table(_)) => {
                found.push(format!("section [{name}]"))
            }
            None => found.push(format!("key {name}")),
        }
    }
}

// ---------------------------------------------------------------- config_toml

/// `_toml_key`: a bare key when it is `[A-Za-z0-9_-]+`, else a JSON string (ensure_ascii=False).
pub fn toml_key(key: &str) -> String {
    if !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return key.to_string();
    }
    toml_key_json(key)
}

fn toml_kind(v: &toml::Value) -> &'static str {
    match v {
        toml::Value::String(_) => "str",
        toml::Value::Integer(_) => "int",
        toml::Value::Float(_) => "float",
        toml::Value::Boolean(_) => "bool",
        toml::Value::Datetime(dt) => match (dt.date, dt.time) {
            (Some(_), Some(_)) => "datetime",
            (Some(_), None) => "date",
            (None, Some(_)) => "time",
            (None, None) => "datetime",
        },
        toml::Value::Array(_) => "list",
        toml::Value::Table(_) => "dict",
    }
}

/// Format a `toml::Value` leaf or list for `config_toml`.
pub fn toml_value_str(v: &toml::Value) -> Result<String, SmError> {
    Ok(match v {
        toml::Value::Boolean(b) => if *b { "true" } else { "false" }.to_string(),
        toml::Value::Integer(i) => i.to_string(),
        toml::Value::Float(f) => format_float(*f),
        toml::Value::String(st) => toml_key_json(st),
        toml::Value::Array(items) => {
            format!(
                "[{}]",
                items
                    .iter()
                    .map(toml_value_str)
                    .collect::<Result<Vec<_>, _>>()?
                    .join(", ")
            )
        }
        other => {
            return Err(SmError::type_(format!(
                "config value {} has no TOML form here",
                other
            )));
        }
    })
}

fn toml_key_json(st: &str) -> String {
    let mut out = String::new();
    encode_json_str(st, false, &mut out);
    out
}

/// Native `config_toml_value(cfg, commented)`: one table per section, sub-tables after plain keys.
pub fn config_toml_value(cfg: &toml::Value, commented: bool) -> Result<String, SmError> {
    let toml::Value::Table(sections) = cfg else {
        return Err(SmError::new(
            Base::Other,
            "AttributeError",
            format!("the config is {}, not a table of sections", toml_kind(cfg)),
        ));
    };
    let mut lines: Vec<String> = Vec::new();
    let pre = if commented { "# " } else { "" };
    for (section, values) in sections {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        if let Some(n) = note(section).filter(|_| commented) {
            lines.push(format!("# {n}"));
        }
        lines.push(format!("[{}]", toml_key(section)));
        let toml::Value::Table(items) = values else {
            return Err(SmError::new(
                Base::Other,
                "AttributeError",
                format!(
                    "config key {section} holds {}, not a [{section}] table",
                    toml_kind(values)
                ),
            ));
        };
        for (key, value) in items
            .iter()
            .filter(|(_, v)| !matches!(v, toml::Value::Table(_)))
        {
            if let Some(n) = note(&format!("{section}.{key}")).filter(|_| commented) {
                lines.push(format!("# {n}"));
            }
            lines.push(format!(
                "{pre}{} = {}",
                toml_key(key),
                toml_value_str(value)?
            ));
        }
        for (key, table) in items {
            let toml::Value::Table(table) = table else {
                continue;
            };
            lines.push(String::new());
            if let Some(n) = note(&format!("{section}.{key}")).filter(|_| commented) {
                lines.push(format!("# {n}"));
            }
            lines.push(format!("[{}.{}]", toml_key(section), toml_key(key)));
            for (k, v) in table {
                lines.push(format!("{pre}{} = {}", toml_key(k), toml_value_str(v)?));
            }
        }
    }
    Ok(lines.join("\n") + "\n")
}

// ---------------------------------------------------------------- scopes

/// `[scopes]` as (path, matchers), sorted by level, so a path comes right before the paths below
/// it (`acme`, `acme/globex`, `acme-x`). Every ancestor of a key is a path too, with no matchers
/// of its own.
pub type Scopes = Vec<(String, Vec<String>)>;

/// The class of the error `scope_matchers` raises; `sm query` prints its text and exits 2.
pub const UNKNOWN_SCOPE: &str = "UnknownScope";

/// Native `[scopes]` reader on `toml::Value`.
pub fn scopes_val(cfg: &toml::Value) -> Result<Scopes, SmError> {
    let Some(toml::Value::Table(pairs)) = cfg.get("scopes") else {
        return Ok(Vec::new());
    };
    let level_ok = |l: &str| {
        !l.is_empty()
            && l.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    };
    let mut out = Scopes::new();
    for (path, v) in pairs {
        let bad = |what: &str| SmError::value(format!("[scopes] path {}: {what}", quote_str(path)));
        if !path.split('/').all(level_ok) {
            return Err(bad("each level must match [A-Za-z0-9_.-]+"));
        }
        let matchers = match v {
            toml::Value::Array(items) => items
                .iter()
                .map(|m| match m {
                    toml::Value::String(m) if !m.is_empty() => Some(m.clone()),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>(),
            _ => None,
        }
        .ok_or_else(|| bad("the value must be a list of non-empty strings"))?;
        out.push((path.clone(), matchers));
    }
    let keys: Vec<String> = out.iter().map(|(k, _)| k.clone()).collect();
    for key in &keys {
        let mut up = key.as_str();
        while let Some((parent, _)) = up.rsplit_once('/') {
            if !out.iter().any(|(k, _)| k == parent) {
                out.push((parent.to_string(), Vec::new()));
            }
            up = parent;
        }
    }
    out.sort_by(|a, b| a.0.split('/').cmp(b.0.split('/')));
    Ok(out)
}

/// The matchers of each path and of every path below it, deduplicated in first-seen order; an
/// unknown path is an `UNKNOWN_SCOPE` error that lists the known ones, or with no scopes, names
/// the config.toml and the line to add (`sm init` writes an empty `[scopes]` header, and a second
/// header breaks the file).
pub fn scope_matchers<S: AsRef<str>>(scopes: &Scopes, paths: &[S]) -> Result<Vec<String>, SmError> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for p in paths.iter().map(AsRef::as_ref) {
        if !scopes.iter().any(|(k, _)| k == p) {
            let known: Vec<&str> = scopes.iter().map(|(k, _)| k.as_str()).collect();
            let msg = if known.is_empty() {
                format!(
                    "unknown scope: {p}; {} lists no scopes: add {} = [\"repo:<name>\"] under a single [scopes] header (README: Multi-repo scopes and maintenance)",
                    home_dir_for(None)?.join("config.toml").display(),
                    toml_key(p)
                )
            } else {
                format!("unknown scope: {p}; known: {}", known.join(", "))
            };
            return Err(SmError::new(Base::Value, UNKNOWN_SCOPE, msg));
        }
        let below = format!("{p}/");
        for (k, m) in scopes {
            if k == p || k.starts_with(&below) {
                for matcher in m {
                    if seen.insert(matcher.as_str()) {
                        out.push(matcher.clone());
                    }
                }
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- repos

/// Repo name -> stored name (`repo_aliases`).
pub type Aliases = IndexMap<String, String>;

/// Native `repo_aliases` reader on `toml::Value`.
pub fn aliases_val(cfg: &toml::Value) -> Aliases {
    match cfg.get("repo_aliases") {
        Some(toml::Value::Table(p)) => p
            .iter()
            .filter_map(|(k, v)| match v {
                toml::Value::String(vs) => Some((k.clone(), vs.clone())),
                _ => None,
            })
            .collect(),
        _ => Aliases::new(),
    }
}

/// Native `cfg["repos"]["roots"]` reader on `toml::Value`.
pub fn roots_val(cfg: &toml::Value) -> Result<Vec<String>, SmError> {
    let repos = cfg.get("repos").ok_or_else(|| SmError::key("repos"))?;
    let raw = repos.get("roots").ok_or_else(|| SmError::key("roots"))?;
    match raw {
        toml::Value::Array(items) => items
            .iter()
            .map(|item| match item {
                toml::Value::String(s) => Ok(s.clone()),
                other => Err(SmError::value(format!(
                    "repos.roots holds {other}, which is not a path; write each root in quotes, for example roots = [\"~/Documents/GitHub\"]"
                ))),
            })
            .collect(),
        toml::Value::String(s) => Ok(s.chars().map(String::from).collect()),
        toml::Value::Table(m) => Ok(m.keys().cloned().collect()),
        other => Err(SmError::type_(format!(
            "repos.roots holds {other}, which is not a list; for example roots = [\"~/Documents/GitHub\"]"
        ))),
    }
}

/// Native `repo_roots_val(cfg)`.
pub fn repo_roots_val(cfg: &toml::Value) -> Result<RepoRoots, SmError> {
    RepoRoots::scan(&roots_val(cfg)?)
}

/// `project_dir_repo(name, repo_aliases, roots)`: the repo a Claude Code project folder name (or
/// a path holding one) names, else "unassigned".
pub fn project_dir_repo<S: AsRef<str>>(
    name: &str,
    repo_aliases: &Aliases,
    roots: &[S],
) -> Result<String, SmError> {
    let repo = RepoRoots::scan(roots)?.repo_from_key(name);
    if repo == "unassigned" {
        return Ok(repo);
    }
    Ok(repo_aliases.get(&repo).cloned().unwrap_or(repo))
}

/// `subprocess.run(argv, capture_output=True, text=True, check=False, timeout=timeout)` inside
/// `except OSError, subprocess.SubprocessError`: None when the command cannot
/// start or times out (only the child is killed), else whether it exited 0 and its stdout. A
/// UnicodeDecodeError of either pipe still raises, as in `Popen.communicate`.
fn run_text(argv: &[String], timeout: f64) -> Result<Option<(bool, String)>, SmError> {
    use crate::service::capture::{Run, is_subprocess_error, run_process};
    match run_process(&Run {
        argv: argv.to_vec(),
        timeout: Some(timeout),
        text: true,
        ..Default::default()
    }) {
        Ok(done) => Ok(Some((done.returncode == 0, done.stdout))),
        Err(e) if e.is(crate::error::Base::Os) || is_subprocess_error(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

thread_local! {
    /// The time `git_common_dir` took on this thread since `take_git_ms` last read it.
    static GIT_TIME: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

/// The milliseconds `git_common_dir` took on this thread since the last call (hook.log `git_ms`).
pub fn take_git_ms() -> i64 {
    GIT_TIME.with(Cell::take).as_millis() as i64
}

const GIT_TIMEOUT_S: f64 = 2.0;
/// A git call that starts at or after the deadline still gets this long, as the store's lock wait
/// gets one 1 ms try.
const GIT_LAST_TRY_S: f64 = 0.1;

/// `git -C <base> rev-parse --git-common-dir` with Python's 2 s timeout (the time left before the
/// deadline, at least GIT_LAST_TRY_S, when that is shorter), text mode; None on any OSError,
/// timeout or non-zero exit. A run that the time left killed is a TimeoutExpired: the prompt hook
/// logs it as its budget.
fn git_common_dir(base: &Path, deadline: Option<Instant>) -> Result<Option<String>, SmError> {
    let base_s = base.to_string_lossy().into_owned();
    let argv = [
        "git".to_string(),
        "-C".to_string(),
        base_s,
        "rev-parse".to_string(),
        "--git-common-dir".to_string(),
    ];
    let timeout = deadline.map_or(GIT_TIMEOUT_S, |d| {
        d.saturating_duration_since(Instant::now())
            .as_secs_f64()
            .clamp(GIT_LAST_TRY_S, GIT_TIMEOUT_S)
    });
    let started = Instant::now();
    let run = run_text(&argv, timeout);
    let took = started.elapsed();
    GIT_TIME.with(|t| t.set(t.get() + took));
    let run = run?;
    // run_text gives None on a timeout or a command that cannot start; only a timeout lasts the
    // whole timeout, which starts after the spawn.
    if run.is_none() && timeout < GIT_TIMEOUT_S && took.as_secs_f64() >= timeout {
        return Err(crate::service::capture::timeout_expired("git", timeout));
    }
    Ok(common_dir_of(run))
}

/// `proc.stdout.strip()` when the run exited 0 and printed something.
fn common_dir_of(run: Option<(bool, String)>) -> Option<String> {
    let (true, out) = run? else { return None };
    let text = out.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// `resolve_repo(cwd, repo_aliases, roots)`: a cwd (or its resolved path) holding a project-folder
/// key under a root names that root's child; else the git repo's folder name; else "unassigned".
pub fn resolve_repo<S: AsRef<str>>(
    cwd: Option<&str>,
    repo_aliases: &Aliases,
    roots: &[S],
) -> Result<String, SmError> {
    resolve_repo_until(cwd, repo_aliases, roots, None)
}

/// `resolve_repo` whose git call ends by the deadline (the prompt hook's).
pub fn resolve_repo_until<S: AsRef<str>>(
    cwd: Option<&str>,
    repo_aliases: &Aliases,
    roots: &[S],
    deadline: Option<Instant>,
) -> Result<String, SmError> {
    let raw_base = match cwd {
        Some(c) => expand_tilde(c)?,
        None => std::env::current_dir().map_err(|e| SmError::from_io(&e, None))?,
    };
    let base = resolve_path(&raw_base)?;
    let markers = roots
        .iter()
        .map(|r| Ok(key_marker(&root_tail(r.as_ref())?)))
        .collect::<Result<Vec<_>, SmError>>()?;
    let raw_s = raw_base.to_string_lossy();
    let base_s = base.to_string_lossy();
    for candidate in [raw_s.as_ref(), base_s.as_ref()] {
        if markers
            .iter()
            .any(|m| !key_segment(candidate, m).is_empty())
        {
            let repo = project_dir_repo(candidate, repo_aliases, roots)?;
            // a key that names no root child (a deleted repo) falls through to git
            if repo != "unassigned" {
                return Ok(repo);
            }
        }
    }
    let mut repo_name = String::new();
    if let Some(out) = git_common_dir(&base, deadline)? {
        let joined = if out.starts_with('/') {
            normalize_path(&out)
        } else {
            normalize_path(&format!("{}/{out}", base.to_string_lossy()))
        };
        let common = resolve_path(&joined)?;
        let cname = file_name_str(&common);
        repo_name = if cname == ".git" {
            common
                .parent()
                .map(|p| file_name_str(p).to_string())
                .unwrap_or_default()
        } else {
            cname.to_string()
        };
    }
    if repo_name.is_empty() {
        return Ok("unassigned".into());
    }
    Ok(repo_aliases.get(&repo_name).cloned().unwrap_or(repo_name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home_with(toml: &str) -> tempfile::TempDir {
        let h = tempfile::tempdir().expect("a temp dir");
        std::fs::write(h.path().join("config.toml"), toml).expect("write config.toml");
        h
    }

    #[test]
    fn defaults_round_trip_through_config_toml() {
        let text = config_toml_value(&defaults_value(), false).unwrap();
        assert!(text.starts_with(
            "[repos]\nroots = []\n\n[repo_aliases]\n\n[prompt_hook]\nenabled = true\n"
        ));
        assert!(text.contains(
            "timeout = 8.0\nlimit = 4\nclaude_bin = \"\"\nextra_stopwords = []\nlocal_min_idf = 8.0\n\n[prompt_hook.projects]\n\n[catch_up]"
        ));
        assert!(text.ends_with("[backup]\ninterval_hours = 24\nkeep = 7\n"));
        assert_eq!(
            config_toml_value(&toml_loads_value(&text).unwrap(), false).unwrap(),
            text
        );
    }

    #[test]
    fn load_merges_known_sections_in_place_and_keeps_file_order() {
        let h = home_with(
            "[backup]\nzeta = 1\nkeep = 3\nalpha = 2\n[nope]\nx = 1\n[prompt_hook.projects]\nZZ = \"z\"\nAA = \"a\"\n",
        );
        let cfg = load_config_value(h.path().to_str()).unwrap();
        let text = config_toml_value(&cfg, false).unwrap();
        assert!(
            text.ends_with("[backup]\ninterval_hours = 24\nkeep = 3\nzeta = 1\nalpha = 2\n"),
            "{text}"
        );
        assert!(
            text.contains("[prompt_hook.projects]\nZZ = \"z\"\nAA = \"a\"\n"),
            "{text}"
        );
        assert!(!text.contains("nope"));
    }

    #[test]
    fn values_and_keys_without_a_toml_form() {
        assert_eq!(toml_key("a-b_9"), "a-b_9");
        assert_eq!(toml_key("a.b"), "\"a.b\"");
        assert_eq!(toml_key(""), "\"\"");
        assert_eq!(toml_key("ë"), "\"ë\"");
        assert_eq!(toml_value_str(&toml::Value::Float(1e16)).unwrap(), "1e+16");
        let tbl_val = toml::Value::Table(toml::Table::new());
        assert!(
            toml_value_str(&tbl_val)
                .unwrap_err()
                .msg
                .contains("has no TOML form here")
        );
    }

    #[test]
    fn toml_ints_in_every_radix() {
        let v = toml_loads_value("a = 0xff\nb = 0o17\nc = 0b101\n").unwrap();
        assert_eq!(v.get("a").and_then(toml::Value::as_integer), Some(255));
        assert_eq!(v.get("b").and_then(toml::Value::as_integer), Some(15));
        assert_eq!(v.get("c").and_then(toml::Value::as_integer), Some(5));
    }

    // Ported config tests with absolute roots and explicit homes so no test sets
    // HOME or SIMPLE_MEMORY_HOME.
    const OWNER_CONFIG: &str = "\n[prompt_hook]\nenabled = true\nmodel = \"haiku\"\ntimeout = 8.0\nlimit = 4\n\n[prompt_hook.projects]\nACME = \"Acme, a repository\"\nops = \"the ops repo\"\n";
    const OWNER_SNIPPET: &str = "\n[repos]\nroots = [\"~/Work/Repos\"]\n\n[repo_aliases]\nanvil-wt = \"anvil\"\n\n[keyword_aliases]\n\"queue lag\" = \"queue-worker\"\n\n[upkeep]\ntasklog_roots = [\"~/Work/Repos\", \"~/ops-logs\"]\nhandoff_dirs = [\"~/Work/Repos/anvil/tmp/handoffs\"]\n";

    fn key_of(path: &std::path::Path) -> String {
        crate::core::refs::encode_project_dir(path.to_str().expect("utf-8 temp path"))
    }

    #[test]
    fn owner_snippet_gives_the_effective_config() {
        let h = home_with(&format!("{OWNER_CONFIG}{OWNER_SNIPPET}"));
        let cfg = load_config_value(h.path().to_str()).unwrap();
        assert_eq!(
            cfg.get("repos").and_then(|r| r.get("roots")),
            Some(&toml::Value::Array(vec![tstr("~/Work/Repos")]))
        );
        assert_eq!(
            cfg.get("repo_aliases")
                .and_then(|a| a.get("anvil-wt"))
                .and_then(toml::Value::as_str),
            Some("anvil")
        );
        // [keyword_aliases] was removed in 0.7.0: load_config drops it as an unknown section
        assert!(cfg.get("keyword_aliases").is_none());
        let ph = cfg.get("prompt_hook").unwrap();
        assert_eq!(ph.get("enabled").and_then(toml::Value::as_bool), Some(true));
        assert_eq!(ph.get("model").and_then(toml::Value::as_str), Some("haiku"));
        assert_eq!(ph.get("timeout").and_then(toml::Value::as_float), Some(8.0));
        assert_eq!(ph.get("limit").and_then(toml::Value::as_integer), Some(4));
        assert_eq!(
            ph.get("projects")
                .and_then(|p| p.get("ACME"))
                .and_then(toml::Value::as_str),
            Some("Acme, a repository")
        );
        assert_eq!(
            cfg.get("upkeep").and_then(|u| u.get("tasklog_roots")),
            Some(&toml::Value::Array(vec![
                tstr("~/Work/Repos"),
                tstr("~/ops-logs"),
            ]))
        );
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(
            load_config_value(empty.path().to_str()).unwrap(),
            defaults_value()
        );
    }

    #[test]
    fn project_dir_decode_covers_the_old_hardcoded_root_cases() {
        let h = tempfile::tempdir().unwrap();
        let root = h.path().join("Work/Repos");
        for name in [
            "anvil",
            "anvil-wt",
            "zenith",
            "zenith-local",
            "tmp",
            ".cache",
        ] {
            std::fs::create_dir_all(root.join(name)).unwrap();
        }
        let roots = [root.to_str().unwrap().to_string()];
        let aliases: Aliases = [("anvil-wt".to_string(), "anvil".to_string())]
            .into_iter()
            .collect();
        let k = key_of(&root);
        for (name, repo) in [
            (format!("{k}-anvil"), "anvil"),
            (format!("{k}-anvil-skills-x"), "anvil"),
            (format!("{k}-anvil--claude-worktrees-u5"), "anvil"),
            (format!("{k}-anvil-wt"), "anvil"),
            (format!("{k}-anvil-wt-gone-branch"), "anvil"),
            (format!("{k}-zenith-local-polls"), "zenith-local"),
            (format!("{k}-zenith-abc-QRT"), "zenith"),
            (
                format!("-private-tmp-u-1000-{k}-zenith-1234-scratchpad"),
                "zenith",
            ),
            (format!("{k}-tmp-x"), "unassigned"),
            (format!("{k}--cache"), "unassigned"),
            (format!("{k}-nope"), "unassigned"),
            (k.clone(), "unassigned"),
            ("-private-tmp".to_string(), "unassigned"),
        ] {
            assert_eq!(
                project_dir_repo(&name, &aliases, &roots).unwrap(),
                repo,
                "{name}"
            );
        }
        // A scratchpad cwd maps through the key it holds.
        let pad = h
            .path()
            .join("u-1000")
            .join(format!("{k}-anvil-wt"))
            .join("sess/scratchpad");
        std::fs::create_dir_all(&pad).unwrap();
        assert_eq!(
            resolve_repo(pad.to_str(), &aliases, &roots).unwrap(),
            "anvil"
        );
    }

    #[test]
    fn a_repo_folder_whose_name_holds_the_root_marker_maps_through_git() {
        let h = tempfile::tempdir().unwrap();
        let git = |p: &std::path::Path| {
            std::fs::create_dir_all(p).unwrap();
            assert!(
                std::process::Command::new("git")
                    .args(["init", "-q"])
                    .arg(p)
                    .status()
                    .unwrap()
                    .success()
            );
        };
        let code = h.path().join("code");
        git(&code.join("claude-code-hooks"));
        let roots = [code.to_str().unwrap().to_string()];
        assert_eq!(
            resolve_repo(
                code.join("claude-code-hooks").to_str(),
                &Aliases::new(),
                &roots
            )
            .unwrap(),
            "claude-code-hooks"
        );
        let gone = h
            .path()
            .join(format!("{}-gone", key_of(&code)))
            .join("repo");
        git(&gone);
        assert_eq!(
            resolve_repo(gone.to_str(), &Aliases::new(), &roots).unwrap(),
            "repo"
        );
        let al: Aliases = [("repo".to_string(), "REPO".to_string())]
            .into_iter()
            .collect();
        assert_eq!(resolve_repo(gone.to_str(), &al, &roots).unwrap(), "REPO");
        // Outside any git repo and key: unassigned.
        assert_eq!(
            resolve_repo(h.path().to_str(), &Aliases::new(), &roots).unwrap(),
            "unassigned"
        );
    }

    #[test]
    fn config_and_resolve_repo_through_aliases() {
        let h = tempfile::tempdir().unwrap();
        let home = h.path().to_str().unwrap();
        assert_eq!(
            db_path_for(Some(home)).unwrap(),
            std::path::PathBuf::from(format!("{home}/memory.db"))
        );
        let code = h.path().join("code");
        std::fs::create_dir_all(code.join("proj-wt")).unwrap();
        std::fs::create_dir_all(code.join("proj")).unwrap();
        std::fs::write(
            h.path().join("config.toml"),
            format!("[repos]\nroots = [\"{}\"]\n[repo_aliases]\n\"proj-wt\" = \"proj\"\n[keyword_aliases]\n\"k8s\" = \"kubernetes\"\n", code.display()),
        )
        .unwrap();
        let cfg = load_config_value(Some(home)).unwrap();
        let (al, rs) = (aliases_val(&cfg), roots_val(&cfg).unwrap());
        assert_eq!(al.get("proj-wt").map(String::as_str), Some("proj"));
        let k = key_of(&code);
        let pad = h
            .path()
            .join("sandbox-1000")
            .join(format!("{k}-proj-wt"))
            .join("sess-01/scratchpad");
        std::fs::create_dir_all(&pad).unwrap();
        assert_eq!(resolve_repo(pad.to_str(), &al, &rs).unwrap(), "proj");
        assert_eq!(
            resolve_repo(pad.to_str(), &al, &[] as &[String]).unwrap(),
            "unassigned"
        );
        let unknown = h
            .path()
            .join("sandbox-1000")
            .join(format!("{k}-nonexistent-repo"))
            .join("sess-02/scratchpad");
        std::fs::create_dir_all(&unknown).unwrap();
        assert_eq!(
            resolve_repo(unknown.to_str(), &al, &rs).unwrap(),
            "unassigned"
        );
    }

    #[test]
    fn round_trips_owner_values_and_commented_defaults() {
        let owner = OWNER_CONFIG.replace(
            "ops = \"the ops repo\"",
            "ops = \"the ops repo\"\n\"Ünï x\" = \"a \\\" b \\\\ c\"",
        );
        let h = home_with(&format!("{owner}{OWNER_SNIPPET}"));
        let cfg = load_config_value(h.path().to_str()).unwrap();
        assert_eq!(
            cfg.get("prompt_hook")
                .and_then(|p| p.get("projects"))
                .and_then(|p| p.get("Ünï x"))
                .and_then(toml::Value::as_str),
            Some("a \" b \\ c")
        );
        assert_eq!(
            toml_loads_value(&config_toml_value(&cfg, false).unwrap()).unwrap(),
            cfg
        );
        let text = config_toml_value(&defaults_value(), true).unwrap();
        let loaded = toml_loads_value(&text).unwrap();
        assert_eq!(
            loaded
                .get("prompt_hook")
                .and_then(|p| p.get("projects"))
                .and_then(toml::Value::as_table)
                .map(|t| t.len()),
            Some(0)
        );
        assert_eq!(
            loaded
                .get("backup")
                .and_then(toml::Value::as_table)
                .map(|t| t.len()),
            Some(0)
        );
        let uncommented: Vec<&str> = text
            .lines()
            .map(|l| match l.strip_prefix("# ") {
                Some(rest)
                    if rest
                        .split_once(" = ")
                        .is_some_and(|(k, _)| !k.contains(' ') || k.starts_with('"')) =>
                {
                    rest
                }
                _ => l,
            })
            .collect();
        assert_eq!(
            toml_loads_value(&uncommented.join("\n")).unwrap(),
            defaults_value()
        );
        let dt_val = toml_loads_value("t = 07:32\n").unwrap();
        assert!(
            toml_value_str(dt_val.get("t").unwrap())
                .unwrap_err()
                .msg
                .contains("has no TOML form")
        );
    }

    #[test]
    fn invalid_toml_raises_toml_decode_error() {
        for bad in ["[backup\nkeep = 1\n", "x = 0x\n", "x = [0b]\n"] {
            assert_eq!(toml_loads_value(bad).unwrap_err().class, "TOMLDecodeError");
        }
        assert_eq!(
            toml_loads_value("x = 0x0\n")
                .unwrap()
                .get("x")
                .and_then(toml::Value::as_integer),
            Some(0)
        );
    }

    #[test]
    fn git_stderr_with_an_undecodable_byte_raises_even_on_a_non_zero_exit() {
        // Python 3.15.1: config.resolve_repo('/nonexistent-sm-f4/\udcff', {}, []) raises
        // UnicodeDecodeError "'utf-8' codec can't decode byte 0xff in position 44: invalid start byte".
        // git -C exits 128 and its stderr holds the path; the position depends on git's wording.
        let err = resolve_repo(
            Some("/nonexistent-sm-f4/\u{10fdff}"),
            &Aliases::new(),
            &[] as &[String],
        )
        .unwrap_err();
        let text = err.python_text();
        assert!(
            text.starts_with(
                "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xff in position "
            ),
            "{text}"
        );
        assert!(text.ends_with(": invalid start byte"), "{text}");
        assert_eq!(
            resolve_repo(
                Some("/nonexistent-sm-f4/x"),
                &Aliases::new(),
                &[] as &[String]
            )
            .unwrap(),
            "unassigned"
        );
    }

    fn sh_run(script: &str, ms: u64) -> Result<Option<(bool, String)>, SmError> {
        run_text(&["sh", "-c", script].map(String::from), ms as f64 / 1000.0)
    }

    #[test]
    fn the_common_dir_is_the_stripped_stdout_of_a_run_that_exited_0() {
        assert_eq!(
            common_dir_of(Some((true, " ../.git\u{2028}\n".into()))),
            Some("../.git".to_string())
        );
        assert_eq!(common_dir_of(Some((true, " \n".into()))), None);
        assert_eq!(common_dir_of(Some((false, ".git\n".into()))), None);
        assert_eq!(common_dir_of(None), None);
    }

    #[test]
    fn run_text_reads_output_past_the_pipe_size_while_waiting() {
        // Python's communicate reads while the child runs; 200,000 bytes fill a 64 KiB pipe.
        let got = sh_run("head -c 200000 /dev/zero | tr '\\0' a", 20_000)
            .unwrap()
            .unwrap();
        assert!(got.0);
        assert_eq!(got.1.len(), 200_000);
    }

    #[test]
    fn run_text_gives_the_exit_status_and_universal_newlines() {
        assert_eq!(
            sh_run("printf 'x\\r\\ny\\rz'; exit 2", 20_000).unwrap(),
            Some((false, "x\ny\nz".to_string()))
        );
        assert_eq!(
            sh_run("exit 0", 20_000).unwrap(),
            Some((true, String::new()))
        );
    }

    #[test]
    fn run_text_decodes_both_pipes_strictly_whatever_the_exit_status() {
        // Python 3.15.1: subprocess.run(["sh", "-c", ...], capture_output=True, text=True) raises
        // UnicodeDecodeError for the first bad pipe, stdout before stderr.
        let err = |script: &str| sh_run(script, 20_000).unwrap_err().python_text();
        assert_eq!(
            err("printf 'a\\377'; exit 3"),
            "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xff in position 1: invalid start byte"
        );
        assert_eq!(
            err("printf 'ok'; printf '\\377' >&2; exit 0"),
            "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xff in position 0: invalid start byte"
        );
        assert_eq!(
            err("printf 'ab\\377'; printf '\\377' >&2; exit 1"),
            "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xff in position 2: invalid start byte"
        );
    }

    #[test]
    fn run_text_is_none_on_a_timeout_or_a_command_that_cannot_start() {
        let started = std::time::Instant::now();
        assert_eq!(sh_run("exec sleep 5", 100).unwrap(), None);
        // The child exits at once but its grandchild keeps both pipes open past the timeout.
        assert_eq!(sh_run("(sleep 2 &); exit 0", 300).unwrap(), None);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
        let missing = run_text(&["/nonexistent-sm-f4/git".to_string()], 1.0);
        assert_eq!(missing.unwrap(), None);
    }

    #[test]
    fn roots_from_a_config_value_of_any_type() {
        // Python 3.15.1's config.repo_roots for lists and non-lists; a non-string entry gets sm's own message.
        let got = |toml: &str| {
            let h = home_with(&format!("[repos]\nroots = {toml}\n"));
            match load_config_value(h.path().to_str()) {
                Ok(cfg) => roots_val(&cfg).map_err(|e| e.python_text()),
                Err(e) => Err(e.msg.replace(&h.path().display().to_string(), "<home>")),
            }
        };
        let not_a_list = |example: &str| {
            Err(format!(
                "<home>/config.toml: repos.roots must be a list, for example {example}"
            ))
        };
        let not_a_path = |v: &str| {
            Err(format!(
                "ValueError: repos.roots holds {v}, which is not a path; write each root in quotes, for example roots = [\"~/Documents/GitHub\"]"
            ))
        };
        assert_eq!(
            got("[\"/x\", \"~/y\"]"),
            Ok(vec!["/x".to_string(), "~/y".to_string()])
        );
        assert_eq!(got("[07:32]"), not_a_path("07:32"));
        assert_eq!(got("[\"/x\", 1]"), not_a_path("1"));
        assert_eq!(got("[1979-05-27]"), not_a_path("1979-05-27"));
        assert_eq!(got("[[\"a\"]]"), not_a_path("[\"a\"]"));
        assert_eq!(got("[5]"), not_a_path("5"));
        // A value that is not a list stops at load, so it is never walked as an iterable.
        assert_eq!(got("07:32"), not_a_list("[]"));
        assert_eq!(got("5"), not_a_list("[]"));
        // a string for a list key is read as a one-item list
        assert_eq!(got("\"ab\""), Ok(vec!["ab".to_string()]));
        assert_eq!(got("{ \"/r\" = 1 }"), not_a_list("[]"));
    }

    #[test]
    fn query_default_bias_round_trips_and_overrides() {
        let text = config_toml_value(&defaults_value(), false).unwrap();
        assert!(
            text.contains("[query]\ndefault_bias = [\"recency\", \"fact\", \"decision\", \"learning\", \"executed\", \"verified\", \"decided\", \"client-stated\"]\n"),
            "{text}"
        );
        let h = home_with("[query]\ndefault_bias = [\"executed\", \"recency\"]\n");
        let cfg = load_config_value(h.path().to_str()).unwrap();
        let q = cfg.get("query").unwrap();
        assert_eq!(
            q.get("default_bias"),
            Some(&toml::Value::Array(vec![tstr("executed"), tstr("recency")]))
        );
    }

    #[test]
    fn a_config_that_does_not_parse_names_the_file_the_place_and_the_next_step() {
        let got = |toml: &str| {
            let h = home_with(toml);
            let msg = load_config_value(h.path().to_str()).unwrap_err().msg;
            msg.replace(&format!("{}/config.toml", h.path().display()), "<cfg>")
        };
        for (input, want_place) in [
            ("[repos]\nroots = ~/code\n", "<cfg>: line 2, column 9:"),
            (
                "[prompt_hook]\nlimit = 2\n[prompt_hook.projects]\n[prompt_hook.projects]\n",
                "<cfg>: line 4, column ",
            ),
            ("[backup]\nkeep = \"3\n", "<cfg>: line 2, column "),
            ("[backup]\nkeep = [1, 2", "<cfg>: the end of the file:"),
        ] {
            let msg = got(input);
            assert!(msg.starts_with(want_place), "{msg}");
            assert!(msg.ends_with("; fix the line, then run sm config"), "{msg}");
        }
    }

    #[test]
    fn every_list_key_reads_a_string_as_one_item_and_refuses_another_type_at_load() {
        let toml::Value::Table(sections) = defaults_value() else {
            panic!("defaults is a table")
        };
        let mut checked = Vec::new();
        for (section, values) in &sections {
            let toml::Value::Table(values) = values else {
                continue;
            };
            for (key, default) in values {
                if !matches!(default, toml::Value::Array(_)) {
                    continue;
                }
                let name = format!("{section}.{key}");
                let h = home_with(&format!("[{section}]\n{key} = \"/a b\"\n"));
                let cfg = format!("{}/config.toml", h.path().display());
                if name == "query.default_bias" {
                    // the comma-separated string default_bias has always taken still loads
                    let got = load_config_value(h.path().to_str()).unwrap();
                    assert_eq!(
                        got.get("query").and_then(|q| q.get("default_bias")),
                        Some(&tstr("/a b"))
                    );
                } else {
                    // a string for a list key is read as a one-item list
                    let got = load_config_value(h.path().to_str()).unwrap();
                    let got = got.get(section).and_then(|s| s.get(key));
                    assert_eq!(got, Some(&toml::Value::Array(vec![tstr("/a b")])), "{cfg}");
                }
                for other in ["5", "true", "{ a = 1 }"] {
                    let h = home_with(&format!("[{section}]\n{key} = {other}\n"));
                    assert_eq!(
                        load_config_value(h.path().to_str()).unwrap_err().msg,
                        format!(
                            "{}/config.toml: {name} must be a list, for example []",
                            h.path().display()
                        )
                    );
                }
                // the example in the message loads when pasted
                let h = home_with(&format!("[{section}]\n{key} = []\n"));
                assert!(load_config_value(h.path().to_str()).is_ok(), "{name}");
                checked.push(name);
            }
        }
        assert_eq!(
            checked,
            [
                "repos.roots",
                "prompt_hook.extra_stopwords",
                "catch_up.skip_if_env",
                "upkeep.tasklog_roots",
                "upkeep.handoff_dirs",
                "query.default_bias"
            ]
        );
        let h = home_with("[upkeep]\ntasklog_roots = []\nhandoff_dirs = [\"/x\"]\n");
        assert!(load_config_value(h.path().to_str()).is_ok());
    }

    #[test]
    fn scope_matchers_deduplicates_preserving_first_seen_order() {
        let h = home_with(
            "[scopes]\nacme = [\"repo:ops\", \"GLX\"]\n\"acme/globex\" = [\"GLX\", \"repo:web\", \"GLX\"]\n\"acme/globex/web\" = [\"repo:web\", \"WEB\"]\n",
        );
        let cfg = load_config_value(h.path().to_str()).unwrap();
        let sc = scopes_val(&cfg).unwrap();
        assert_eq!(
            scope_matchers(&sc, &["acme", "acme/globex"]).unwrap(),
            vec!["repo:ops", "GLX", "repo:web", "WEB"]
        );
        assert_eq!(
            scope_matchers(&sc, &["acme/globex/web", "acme"]).unwrap(),
            vec!["repo:web", "WEB", "repo:ops", "GLX"]
        );
    }
}

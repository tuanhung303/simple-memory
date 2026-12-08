use std::io::Write;
use std::path::Path;

use serde_json::{Value, json};

use crate::cli::query::shlex_quote;
use crate::config::{
    config_toml_value, db_path_for, defaults_value, home_dir_for, load_config_value,
};
use crate::core::path::{ensure_dir, expand_tilde, fs_path};
use crate::core::text::{check_utf8, quote_str, splitlines};
use crate::error::SmError;
use crate::store::connect::connect;

pub const CONFIG_HEADER: &str = "\
# simple-memory config. Each key shows its default as a comment; remove the `# ` to change it.
# `sm config` prints the config in effect. Keep project-specific aliases here, never in a repo.
";

/// Where each harness keeps its hooks, in the order `hooks print` offers them.
pub const HOOK_TARGETS: [(&str, &str); 3] = [
    (
        "claude-code",
        "the top level of ~/.claude/settings.json (or a project's .claude/settings.json): the fragment already holds the \"hooks\" key",
    ),
    ("agy", "~/.gemini/config/hooks.json"),
    (
        "mcp",
        "the top level of a project's .mcp.json (or of another MCP client's config): the fragment already holds the \"mcpServers\" key",
    ),
];

/// `DEFAULTS["automemory"]["root"]`.
fn default_automemory_root() -> String {
    let defaults = defaults_value();
    let root = defaults
        .get("automemory")
        .and_then(|a| a.get("root"))
        .and_then(toml::Value::as_str);
    match root {
        Some(v) => v.to_string(),
        None => unreachable!("DEFAULTS holds automemory.root"),
    }
}

fn toml_truthy(v: &toml::Value) -> bool {
    match v {
        toml::Value::Boolean(b) => *b,
        toml::Value::Integer(i) => *i != 0,
        toml::Value::Float(x) => *x != 0.0,
        toml::Value::String(s) => !s.is_empty(),
        toml::Value::Array(a) => !a.is_empty(),
        toml::Value::Table(t) => !t.is_empty(),
        toml::Value::Datetime(_) => true,
    }
}

/// The commented defaults; automemory is switched off when Claude Code is absent
/// (capture is off by default either way).
pub fn config_text(claude_projects: &Path) -> Result<String, SmError> {
    let text = format!(
        "{CONFIG_HEADER}\n{}",
        config_toml_value(&defaults_value(), true)?
    );
    if claude_projects.is_dir() {
        return Ok(text);
    }
    let mut lines: Vec<String> = Vec::new();
    let mut section = String::new();
    for line in splitlines(&text, false) {
        if line.starts_with('[') {
            section = line.trim_matches(['[', ']']).to_string();
        }
        if section == "automemory" && line == "# enabled = true" {
            lines.push(format!(
                "enabled = false  # no {} at sm init",
                claude_projects.display()
            ));
        } else {
            lines.push(line.to_string());
        }
    }
    Ok(lines.join("\n") + "\n")
}

/// `run_init(home)`: create the home, the database and a commented config.toml; an existing
/// file is kept as it is. Returns one line per step, for the CLI to print.
pub fn run_init(home: Option<&str>) -> Result<Vec<String>, SmError> {
    let h = home_dir_for(home)?;
    let h_str = h.to_string_lossy().into_owned();
    let mut done = Vec::new();
    done.push(format!(
        "{} home {h_str}",
        if h.is_dir() { "kept" } else { "created" },
    ));
    ensure_dir(&h)?;
    let db = db_path_for(Some(&h_str))?;
    let db_str = db.to_string_lossy().into_owned();
    let had_db = db.is_file();
    drop(connect(&db_str, None)?);
    done.push(format!(
        "{} database {db_str}",
        if had_db { "kept" } else { "created" },
    ));
    let cfg = h.join("config.toml");
    let cfg_str = cfg.to_string_lossy().into_owned();
    let claude_projects = expand_tilde(&default_automemory_root())?;
    let claude_str = claude_projects.to_string_lossy().into_owned();
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&cfg)
    {
        Ok(mut fh) => {
            let text = config_text(&claude_projects)?;
            check_utf8(&text)?;
            fh.write_all(text.as_bytes())
                .map_err(|e| SmError::from_io(&e, None))?;
            done.push(format!("created config {cfg_str}"));
            if !claude_projects.is_dir() {
                done.push(format!("no {claude_str}: automemory is off in {cfg_str}"));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            done.push(format!(
                "kept config {cfg_str} (sm init never overwrites it)"
            ));
        }
        Err(e) => return Err(SmError::from_io(&e, Some(&cfg))),
    }
    // a config that does not load: sm init names its error on stderr
    if claude_projects.is_dir()
        && let Ok(now) = load_config_value(Some(&h_str))
    {
        let mut off = Vec::new();
        for section in ["automemory", "capture"] {
            let enabled = now
                .get(section)
                .and_then(|t| t.get("enabled"))
                .is_some_and(toml_truthy);
            if !enabled {
                off.push(format!("[{section}]"));
            }
        }
        if off.first().is_some_and(|s| s == "[automemory]") {
            let what = if off.len() == 2 {
                "import its memory files and write session cards"
            } else {
                "import its memory files"
            };
            done.push(format!(
                "{claude_str} exists now: set enabled = true under {} in {cfg_str} to {what}",
                off.join(" and "),
            ));
        } else if off.iter().any(|s| s == "[capture]") {
            done.push(format!(
                "session cards are off: set enabled = true under [capture] in {cfg_str} to write them (sends transcript excerpts to Haiku)"
            ));
        }
    }
    Ok(done)
}

/// `os.path.split(p)` on posix.
fn path_split(p: &str) -> (&str, &str) {
    let i = p.rfind('/').map_or(0, |i| i + 1);
    let (head, tail) = p.split_at(i);
    if !head.is_empty() && head.bytes().any(|b| b != b'/') {
        return (head.trim_end_matches('/'), tail);
    }
    (head, tail)
}

/// `os.path.join(a, b)` on posix, for a relative `b`.
fn path_join(a: &str, b: &str) -> String {
    if b.starts_with('/') {
        b.to_string()
    } else if a.is_empty() || a.ends_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}/{b}")
    }
}

/// `shutil._access_check(fn, os.F_OK | os.X_OK)`: exists, executable by the real uid, not a folder.
fn access_check(name: &str) -> bool {
    let os = fs_path(name);
    let Ok(meta) = std::fs::metadata(&os) else {
        return false;
    };
    let Ok(c) = std::ffi::CString::new(std::os::unix::ffi::OsStrExt::as_bytes(os.as_os_str()))
    else {
        return false;
    };
    // SAFETY: access(2) reads a NUL-terminated path that `c` owns for the call.
    let ok = unsafe { libc::access(c.as_ptr(), libc::F_OK | libc::X_OK) } == 0;
    ok && !meta.is_dir()
}

/// `os.confstr("CS_PATH")`.
fn cs_path() -> String {
    // SAFETY: confstr with a null buffer returns the size it needs; the second call fills `buf`.
    unsafe {
        let n = libc::confstr(libc::_CS_PATH, std::ptr::null_mut(), 0);
        if n == 0 {
            return "/bin:/usr/bin".into();
        }
        let mut buf = vec![0u8; n];
        libc::confstr(libc::_CS_PATH, buf.as_mut_ptr().cast(), n);
        buf.truncate(n - 1);
        String::from_utf8_lossy(&buf).into_owned()
    }
}

/// `shutil.which(cmd, path=path)` on posix with the default mode.
pub fn which(cmd: &str, path: Option<&str>) -> Option<String> {
    let (dirname, cmd) = path_split(cmd);
    let dirs: Vec<String> = if !dirname.is_empty() {
        vec![dirname.to_string()]
    } else {
        let path = match path {
            Some(p) => p.to_string(),
            None => match std::env::var_os("PATH") {
                Some(p) => p.to_string_lossy().into_owned(),
                None => cs_path(),
            },
        };
        if path.is_empty() {
            return None;
        }
        path.split(':').map(String::from).collect()
    };
    // Python skips a folder it has seen; a second look gives the same answer, so none is kept.
    for dir in &dirs {
        let name = path_join(dir, cmd);
        if access_check(&name) {
            return Some(name);
        }
    }
    None
}

/// The `sm` a hook should run: the one on PATH, else this binary with a note for stderr.
pub fn hook_binary() -> Result<(String, Option<String>), SmError> {
    if let Some(on_path) = which("sm", None) {
        return Ok((on_path, None));
    }
    let exe = std::env::current_exe().map_err(|e| SmError::from_io(&e, None))?;
    let exe = std::fs::canonicalize(&exe)
        .map_err(|e| SmError::from_io(&e, Some(&exe)))?
        .to_string_lossy()
        .into_owned();
    let note = format!("no sm on PATH: the command names this binary, {exe}");
    Ok((exe, Some(note)))
}

/// Native `hook_snippet` returning `serde_json::Value`.
pub fn hook_snippet_json(harness: &str, binary: &str) -> Result<Value, SmError> {
    if harness == "mcp" {
        return Ok(json!({
            "mcpServers": {
                "simple-memory": {
                    "type": "stdio",
                    "command": binary,
                    "args": ["mcp"],
                }
            }
        }));
    }
    let command = format!("{} hook prompt", shlex_quote(binary));
    if harness == "claude-code" {
        return Ok(json!({
            "hooks": {
                "UserPromptSubmit": [{
                    "hooks": [{
                        "type": "command",
                        "command": command,
                        "timeout": 15,
                    }]
                }]
            }
        }));
    }
    if harness == "agy" {
        return Ok(json!({
            "sm-recall": {
                "PreInvocation": [{
                    "type": "command",
                    "command": format!("{command} --agy"),
                    "timeout": 15,
                }]
            }
        }));
    }
    let names: Vec<&str> = HOOK_TARGETS.iter().map(|(k, _)| *k).collect();
    Err(SmError::value(format!(
        "unknown harness {}; expected one of {}",
        quote_str(harness),
        names.join(", ")
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::json::dumps_ascii;

    /// The first lines of Python's `_config_text` (at 555b8f2) and the blank line after.
    const PY_HEADER: &str = "# simple-memory config. Each key shows its default as a comment; remove the `# ` to change it.\n\
                             # `sm config` prints the config in effect. Keep project-specific aliases here, never in a repo.\n\n";

    fn tmp() -> (tempfile::TempDir, String) {
        let t = tempfile::tempdir().expect("a temp dir");
        let h = t.path().to_str().expect("a utf-8 temp path").to_string();
        (t, h)
    }

    #[test]
    fn config_text_ships_capture_off_and_turns_off_automemory_only_when_claude_code_is_absent() {
        let (_t, d) = tmp();
        let present = Path::new(&d);
        let full = format!(
            "{PY_HEADER}{}",
            config_toml_value(&defaults_value(), true).unwrap()
        );
        assert_eq!(config_text(present).unwrap(), full);
        let mut section = "";
        let mut capture_enabled = Vec::new();
        for l in full.lines() {
            if l.starts_with('[') {
                section = l;
            }
            if section == "[capture]" && l.contains("enabled =") {
                capture_enabled.push(l);
            }
        }
        assert_eq!(capture_enabled, ["# enabled = false"]);
        let absent = Path::new(&d).join("none");
        let text = config_text(&absent).unwrap();
        let off = format!("enabled = false  # no {d}/none at sm init");
        let switched: Vec<&str> = text.lines().filter(|l| *l == off).collect();
        assert_eq!(switched.len(), 1);
        assert_eq!(text.replace(&off, "# enabled = true"), full);
        for l in text.lines() {
            if l.starts_with('[') {
                section = l;
            }
            if l == off {
                assert_eq!(section, "[automemory]");
            }
        }
    }

    #[test]
    fn init_creates_home_database_and_config_then_keeps_them() {
        let (_t, d) = tmp();
        let h = format!("{d}/h");
        let lines = run_init(Some(&h)).unwrap();
        assert_eq!(
            lines[..3],
            [
                format!("created home {h}"),
                format!("created database {h}/memory.db"),
                format!("created config {h}/config.toml")
            ]
        );
        let c = rusqlite::Connection::open(format!("{h}/memory.db")).unwrap();
        assert_eq!(
            c.query_row("SELECT count(*) FROM items", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        let cfg = format!("{h}/config.toml");
        let claude = expand_tilde("~/.claude/projects").unwrap();
        let note = if claude.is_dir() {
            format!(
                "session cards are off: set enabled = true under [capture] in {h}/config.toml to write them (sends transcript excerpts to Haiku)"
            )
        } else {
            format!(
                "no {}: automemory is off in {h}/config.toml",
                claude.display()
            )
        };
        assert_eq!(lines[3..], [note]);
        assert_eq!(
            std::fs::read_to_string(&cfg).unwrap(),
            config_text(&claude).unwrap()
        );
        std::fs::write(&cfg, "[prompt_hook]\nlimit = 2\n").unwrap();
        assert_eq!(
            run_init(Some(&h)).unwrap(),
            [
                format!("kept home {h}"),
                format!("kept database {h}/memory.db"),
                format!("kept config {h}/config.toml (sm init never overwrites it)"),
            ]
        );
        assert_eq!(
            std::fs::read_to_string(&cfg).unwrap(),
            "[prompt_hook]\nlimit = 2\n"
        );
    }

    /// With `~/.claude/projects` present, init writes every default as a comment and only notes
    /// that session cards are opt-in. HOME is the process's, so the check runs in a child test
    /// process with its own HOME.
    #[test]
    fn init_with_claude_code_present_leaves_every_default_on() {
        if let Some(h) = std::env::var_os("SM_D2_INIT_CHILD") {
            let h = h.into_string().unwrap();
            let lines = run_init(Some(&h)).unwrap();
            assert_eq!(lines.len(), 4, "{lines:?}");
            assert!(lines[3].starts_with("session cards are off"), "{lines:?}");
            let full = format!(
                "{PY_HEADER}{}",
                config_toml_value(&defaults_value(), true).unwrap()
            );
            assert_eq!(
                std::fs::read_to_string(format!("{h}/config.toml")).unwrap(),
                full
            );
            return;
        }
        let (_t, d) = tmp();
        std::fs::create_dir_all(format!("{d}/.claude/projects")).unwrap();
        let name = "service::setup::tests::init_with_claude_code_present_leaves_every_default_on";
        let st = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name, "--exact", "--quiet"])
            .env("HOME", &d)
            .env("SM_D2_INIT_CHILD", format!("{d}/h"))
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&st.stdout);
        assert!(st.status.success() && text.contains("1 passed"), "{text}");
    }

    #[test]
    fn init_keeps_a_dangling_symlink_config_and_fails_on_a_file_home() {
        let (_t, d) = tmp();
        let h = format!("{d}/h");
        std::fs::create_dir(&h).unwrap();
        std::os::unix::fs::symlink(format!("{h}/elsewhere.toml"), format!("{h}/config.toml"))
            .unwrap();
        let lines = run_init(Some(&h)).unwrap();
        assert_eq!(
            lines[2],
            format!("kept config {h}/config.toml (sm init never overwrites it)")
        );
        assert!(!Path::new(&format!("{h}/elsewhere.toml")).exists());
        let f = format!("{d}/file");
        std::fs::write(&f, "not a folder").unwrap();
        let e = run_init(Some(&f)).unwrap_err();
        assert_eq!(
            e.python_text(),
            format!("FileExistsError: [Errno 17] File exists: '{f}'")
        );
    }

    #[test]
    fn init_keeps_a_config_toml_folder_since_open_x_says_it_exists() {
        let (_t, d) = tmp();
        std::fs::create_dir_all(format!("{d}/config.toml")).unwrap();
        let lines = run_init(Some(&d)).unwrap();
        assert_eq!(
            lines[2],
            format!("kept config {d}/config.toml (sm init never overwrites it)")
        );
    }

    #[test]
    fn hook_snippet_gives_each_harness_fragment() {
        let cc = hook_snippet_json("claude-code", "/x/bin/sm").unwrap();
        assert_eq!(
            dumps_ascii(&cc),
            r#"{"hooks": {"UserPromptSubmit": [{"hooks": [{"type": "command", "command": "/x/bin/sm hook prompt", "timeout": 15}]}]}}"#
        );
        let agy = hook_snippet_json("agy", "/x/bin/sm").unwrap();
        assert_eq!(
            dumps_ascii(&agy),
            r#"{"sm-recall": {"PreInvocation": [{"type": "command", "command": "/x/bin/sm hook prompt --agy", "timeout": 15}]}}"#
        );
        let mcp = hook_snippet_json("mcp", "/x/bin/sm").unwrap();
        assert_eq!(
            dumps_ascii(&mcp),
            r#"{"mcpServers": {"simple-memory": {"type": "stdio", "command": "/x/bin/sm", "args": ["mcp"]}}}"#
        );
        let odd = "/x/My Tools/it's/sm";
        let cc = dumps_ascii(&hook_snippet_json("claude-code", odd).unwrap());
        assert!(
            cc.contains(r#""command": "'/x/My Tools/it'\"'\"'s/sm' hook prompt""#),
            "{cc}"
        );
        let agy = dumps_ascii(&hook_snippet_json("agy", odd).unwrap());
        assert!(
            agy.contains(r#""command": "'/x/My Tools/it'\"'\"'s/sm' hook prompt --agy""#),
            "{agy}"
        );
        let mcp = dumps_ascii(&hook_snippet_json("mcp", odd).unwrap());
        assert!(
            mcp.contains(r#""command": "/x/My Tools/it's/sm", "args": ["mcp"]"#),
            "{mcp}"
        );
        let e = hook_snippet_json("vim", "/x/bin/sm").unwrap_err();
        assert_eq!(
            e.python_text(),
            "ValueError: unknown harness 'vim'; expected one of claude-code, agy, mcp"
        );
    }

    /// The hook binary is the `sm` found on PATH (an npm wrapper or this binary: no note), else
    /// this binary with a note. PATH is the process's, so each case runs in a child test process.
    #[test]
    fn hook_binary_names_the_sm_on_path_or_this_binary() {
        use std::os::unix::fs::PermissionsExt;
        if let Some(want) = std::env::var_os("SM_F5_HOOK_WANT") {
            let note = std::env::var("SM_F5_HOOK_NOTE").unwrap();
            let got = hook_binary().unwrap();
            assert_eq!(got.0, want.into_string().unwrap());
            assert_eq!(got.1, Some(note).filter(|n| !n.is_empty()));
            return;
        }
        let (_t, d) = tmp();
        std::fs::create_dir(format!("{d}/bin")).unwrap();
        std::fs::create_dir(format!("{d}/empty")).unwrap();
        std::fs::create_dir(format!("{d}/link")).unwrap();
        std::fs::write(format!("{d}/bin/sm"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(
            format!("{d}/bin/sm"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        let exe = std::fs::canonicalize(std::env::current_exe().unwrap()).unwrap();
        let exe = exe.to_str().unwrap();
        std::os::unix::fs::symlink(exe, format!("{d}/link/sm")).unwrap();
        let name = "service::setup::tests::hook_binary_names_the_sm_on_path_or_this_binary";
        for (path, want, note) in [
            (format!("{d}/bin"), format!("{d}/bin/sm"), String::new()),
            (
                format!("{d}/empty"),
                exe.to_string(),
                format!("no sm on PATH: the command names this binary, {exe}"),
            ),
            (format!("{d}/link"), format!("{d}/link/sm"), String::new()),
        ] {
            let st = std::process::Command::new(exe)
                .args([name, "--exact", "--quiet"])
                .env("PATH", &path)
                .env("SM_F5_HOOK_WANT", &want)
                .env("SM_F5_HOOK_NOTE", &note)
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&st.stdout);
            assert!(
                st.status.success() && text.contains("1 passed"),
                "PATH={path}: {text}"
            );
        }
    }

    #[test]
    fn which_finds_an_executable_file_on_the_path_only() {
        use std::os::unix::fs::PermissionsExt;
        let (_t, d) = tmp();
        for (dir, mode) in [("bin", 0o755), ("noexec", 0o644)] {
            std::fs::create_dir(format!("{d}/{dir}")).unwrap();
            std::fs::write(format!("{d}/{dir}/sm"), "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(
                format!("{d}/{dir}/sm"),
                std::fs::Permissions::from_mode(mode),
            )
            .unwrap();
        }
        std::fs::create_dir_all(format!("{d}/dir/sm")).unwrap();
        let found = Some(format!("{d}/bin/sm"));
        assert_eq!(
            which("sm", Some(&format!("{d}/noexec:{d}/dir:{d}/bin"))),
            found
        );
        assert_eq!(which("sm", Some(&format!("{d}/bin/"))), found);
        assert_eq!(which("sm", Some(&format!("{d}/noexec:{d}/dir"))), None);
        assert_eq!(which("sm", Some("")), None);
        assert_eq!(which(&format!("{d}/bin/sm"), Some("/nowhere")), found);
        assert_eq!(which(&format!("{d}/noexec/sm"), None), None);
    }

    /// `PATH=''` matches nothing, while `PATH=':'` looks in the current folder. The cwd is the
    /// process's, so the check runs in a child test process started in a folder holding `sm`.
    #[test]
    fn which_with_an_empty_path_finds_nothing_but_a_colon_looks_in_the_cwd() {
        use std::os::unix::fs::PermissionsExt;
        if std::env::var_os("SM_D2_WHICH_CHILD").is_some() {
            assert_eq!(which("sm", Some("")), None);
            assert_eq!(which("sm", Some(":")), Some("sm".to_string()));
            return;
        }
        let (_t, d) = tmp();
        std::fs::write(format!("{d}/sm"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(format!("{d}/sm"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        let name = "service::setup::tests::which_with_an_empty_path_finds_nothing_but_a_colon_looks_in_the_cwd";
        let st = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name, "--exact", "--quiet"])
            .env("SM_D2_WHICH_CHILD", "1")
            .current_dir(&d)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&st.stdout);
        assert!(st.status.success() && text.contains("1 passed"), "{text}");
    }

    #[test]
    fn path_split_and_join_follow_posixpath() {
        assert_eq!(path_split("sm"), ("", "sm"));
        assert_eq!(path_split("/a/b//sm"), ("/a/b", "sm"));
        assert_eq!(path_split("//sm"), ("//", "sm"));
        assert_eq!(path_join("", "sm"), "sm");
        assert_eq!(path_join("/a/", "sm"), "/a/sm");
        assert_eq!(path_join("/a", "sm"), "/a/sm");
    }
}

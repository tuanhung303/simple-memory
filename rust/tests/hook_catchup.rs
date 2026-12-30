//! `sm hook prompt` as Claude Code and agy run it: a subprocess with a prompt payload on stdin.
//! Ports of the CLI and catch-up-start tests of the Python recall tests (Python main
//! 555b8f2): test_cli_hook_prints_valid_output_for_both_harnesses, the SM_PROMPT_HOOK=0 half of
//! test_run_prompt_hook_off_switches, and four of the five test_catch_up_* tests (the fifth,
//! test_catch_up_start_error_never_breaks_the_hook_output, is a unit test in src/cli/hook.rs).
//!
//! The last tests are Rust's own: a `git` first on PATH that hangs, for the hook's budget.
//!
//! Every sm process runs with HOME and SIMPLE_MEMORY_HOME in a temp folder. The catch-up child
//! is the real `sm import catch-up --quiet` on that folder. A test waits for its catchup.log
//! row before it ends, so no child writes into a folder that was deleted.

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use common::busy_reference;

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new(config: &str) -> Env {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("home")).unwrap();
        std::fs::write(dir.path().join("home/config.toml"), config).unwrap();
        Env { dir }
    }

    fn home(&self) -> String {
        format!("{}/home", self.dir.path().display())
    }

    /// A claude stand-in that answers with `query` and records that it ran.
    fn fake_claude(&self, query: &str) -> String {
        let path = format!("{}/fake-claude.sh", self.dir.path().display());
        std::fs::write(
            &path,
            format!(
                "#!/bin/sh\ncat >/dev/null\ntouch '{}/claude-ran'\necho '{query}'\n",
                self.dir.path().display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn run(&self, args: &[&str], stdin: &str, extra: &[(&str, &str)]) -> (i32, String, String) {
        let mut c = Command::new(env!("CARGO_BIN_EXE_sm"));
        c.args(args)
            .env("HOME", self.dir.path())
            .env("SIMPLE_MEMORY_HOME", self.home())
            .env_remove("SM_PROMPT_HOOK")
            .env_remove("SM_SKIP_CATCHUP")
            .env_remove("CLAUDE_CODE_ENTRYPOINT")
            .current_dir(self.dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in extra {
            c.env(k, v);
        }
        let mut child = c.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        (
            out.status.code().unwrap(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    }

    fn put(&self, text: &str) {
        let (code, _, err) = self.run(
            &[
                "put", text, "--tag", "decided", "--kind", "decision", "--repo", "global",
            ],
            "",
            &[],
        );
        assert_eq!(code, 0, "{err}");
    }

    /// Wait until every started catch-up wrote its catchup.log row.
    fn wait_for_children(&self, n: usize) {
        let log = format!("{}/catchup.log", self.home());
        for _ in 0..300 {
            if std::fs::read_to_string(&log)
                .map(|t| t.lines().count() >= n)
                .unwrap_or(false)
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("the catch-up child wrote no catchup.log row");
    }

    fn set_stamp_age(&self, minutes: u64) {
        let stamp = format!("{}/hook/catchup.stamp", self.home());
        let f = std::fs::OpenOptions::new()
            .write(true)
            .open(&stamp)
            .unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(minutes * 60))
            .unwrap();
    }

    fn stamp_mtime(&self) -> SystemTime {
        std::fs::metadata(format!("{}/hook/catchup.stamp", self.home()))
            .unwrap()
            .modified()
            .unwrap()
    }
}

const OFF: &str = "[catch_up]\nenabled = false\n";

fn payload(prompt: &str) -> String {
    serde_json::json!({"prompt": prompt, "cwd": "/nonexistent-sm-r2"}).to_string()
}

#[test]
fn cli_hook_prints_valid_output_for_both_harnesses() {
    // test_cli_hook_prints_valid_output_for_both_harnesses
    let env = Env::new("");
    let claude = env.fake_claude("1:2");
    std::fs::write(
        env.home() + "/config.toml",
        format!("{OFF}[prompt_hook]\nclaude_bin = \"{claude}\"\n"),
    )
    .unwrap();
    env.put("R6 stays reverted: narrowing prune_stale() loses old catches");
    let p = payload("is R6 reverted yet or do we still wait");
    let (code, out, _) = env.run(&["hook", "prompt"], &p, &[]);
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let ctx = v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert_eq!(v["hookSpecificOutput"]["hookEventName"], "UserPromptSubmit");
    assert!(
        ctx.contains("query \"r6 reverted\"") && ctx.contains("R6 stays reverted"),
        "{ctx}"
    );

    let (_, out, _) = env.run(&["hook", "prompt", "--agy"], &p, &[]);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let steps = v["injectSteps"].as_array().unwrap();
    assert_eq!(steps.len(), 1);
    assert!(
        steps[0]["ephemeralMessage"]
            .as_str()
            .unwrap()
            .contains("R6 stays reverted")
    );

    assert_eq!(env.run(&["hook", "prompt"], &payload("ok"), &[]).1, "");
    let (code, out, err) = env.run(&["hook", "prompt"], "not json", &[]);
    assert_eq!((code, out.as_str()), (0, ""));
    assert!(err.starts_with("sm hook: "), "{err}");
    let (_, out, _) = env.run(&["hook", "prompt", "--agy"], "not json", &[]);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&out).unwrap(),
        serde_json::json!({"injectSteps": []})
    );
}

#[test]
fn a_hermes_hook_reads_pre_llm_call_and_answers_with_top_level_context() {
    // Hermes's shell hook sends `pre_llm_call` with the prompt under `extra.user_message` and
    // reads `{"context": ...}` back; Claude Code's `hookSpecificOutput` would be ignored there.
    let env = Env::new("");
    let claude = env.fake_claude("1:2");
    std::fs::write(
        env.home() + "/config.toml",
        format!("{OFF}[prompt_hook]\nclaude_bin = \"{claude}\"\n"),
    )
    .unwrap();
    env.put("R6 stays reverted: narrowing prune_stale() loses old catches");
    let pre_llm_call = |prompt: &str| {
        serde_json::json!({
            "hook_event_name": "pre_llm_call",
            "session_id": "s-hermes-1",
            "cwd": "/nonexistent-sm-r2",
            "extra": {"user_message": prompt, "is_first_turn": true},
        })
        .to_string()
    };
    let (code, out, err) = env.run(
        &["hook", "prompt", "--harness", "hermes"],
        &pre_llm_call("is R6 reverted yet or do we still wait"),
        &[],
    );
    assert_eq!(code, 0, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let obj = v.as_object().unwrap();
    assert_eq!(obj.keys().collect::<Vec<_>>(), ["context"], "{out}");
    let ctx = v["context"].as_str().unwrap();
    assert!(
        ctx.contains("query \"r6 reverted\"") && ctx.contains("R6 stays reverted"),
        "{ctx}"
    );
    // nothing to inject, or a payload that does not parse: no output at all
    let (code, out, _) = env.run(
        &["hook", "prompt", "--harness", "hermes"],
        &pre_llm_call("ok"),
        &[],
    );
    assert_eq!((code, out.as_str()), (0, ""));
    let (code, out, err) = env.run(&["hook", "prompt", "--harness", "hermes"], "not json", &[]);
    assert_eq!((code, out.as_str()), (0, ""));
    assert!(err.starts_with("sm hook: "), "{err}");
}

#[test]
fn a_headless_claude_run_calls_no_model_unless_the_switch_turns_it_on() {
    let env = Env::new("");
    let claude = env.fake_claude("1:2");
    std::fs::write(
        env.home() + "/config.toml",
        format!("{OFF}[prompt_hook]\nclaude_bin = \"{claude}\"\n"),
    )
    .unwrap();
    env.put("R6 stays reverted: narrowing prune_stale() loses old catches");
    let ran = format!("{}/claude-ran", env.dir.path().display());
    let (code, out, _) = env.run(
        &["hook", "prompt"],
        &payload("is R6 reverted yet or do we still wait"),
        &[("CLAUDE_CODE_ENTRYPOINT", "sdk-cli")],
    );
    assert_eq!((code, out.as_str()), (0, ""));
    assert!(!Path::new(&ran).exists(), "claude -p: no Haiku call");
    let (code, out, _) = env.run(
        &["hook", "prompt"],
        &payload("is R6 reverted yet or do we still wait"),
        &[
            ("CLAUDE_CODE_ENTRYPOINT", "sdk-cli"),
            ("SM_PROMPT_HOOK", "1"),
        ],
    );
    assert_eq!(code, 0);
    assert!(
        out.contains("R6 stays reverted"),
        "SM_PROMPT_HOOK=1 brings recall back: {out}"
    );
}

#[test]
fn run_prompt_hook_sm_prompt_hook_zero_calls_no_model() {
    // test_run_prompt_hook_off_switches, the SM_PROMPT_HOOK=0 half
    let env = Env::new("");
    let claude = env.fake_claude("1:2");
    std::fs::write(
        env.home() + "/config.toml",
        format!("{OFF}[prompt_hook]\nclaude_bin = \"{claude}\"\n"),
    )
    .unwrap();
    env.put("R6 stays reverted: narrowing prune_stale() loses old catches");
    let (code, out, _) = env.run(
        &["hook", "prompt"],
        &payload("is R6 reverted yet or do we still wait"),
        &[("SM_PROMPT_HOOK", "0")],
    );
    assert_eq!((code, out.as_str()), (0, ""));
    assert!(!Path::new(&format!("{}/claude-ran", env.dir.path().display())).exists());
}

#[test]
fn catch_up_starts_detached_only_when_the_stamp_is_missing_or_old() {
    // test_catch_up_starts_detached_only_when_the_stamp_is_missing_or_old, with the
    // test_catch_up_child_runs_on_the_home_the_hook_was_given check: the child's catchup.log lands
    // in the hook's home.
    let env = Env::new("[prompt_hook]\n");
    env.run(&["hook", "prompt"], &payload("ok"), &[]);
    // The hook touches the stamp before every start, so a stamp that did not move shows no start.
    env.wait_for_children(1);
    assert!(Path::new(&format!("{}/hook/catchup.stamp", env.home())).is_file());
    let first = env.stamp_mtime();
    env.run(&["hook", "prompt"], &payload("ok"), &[]);
    assert_eq!(env.stamp_mtime(), first);
    env.set_stamp_age(11);
    let old = SystemTime::now() - Duration::from_secs(11 * 60);
    env.run(
        &["hook", "prompt", "--agy"],
        "{\"lastUserInput\": \"ok\"}",
        &[],
    );
    assert!(env.stamp_mtime() > old + Duration::from_secs(60));
    env.wait_for_children(2);
}

#[test]
fn a_catch_up_the_hook_starts_names_the_harness_that_ran_the_hook() {
    // This test process plays the harness: the hook is its child, so the catch-up row must name
    // this process, not the hook (gone by then) or the detached catch-up's own parent.
    let env = Env::new("[prompt_hook]\n");
    env.run(
        &["hook", "prompt"],
        &payload("ok"),
        &[("SM_CATCHUP_CALLER", "")],
    );
    env.wait_for_children(1);
    let log = std::fs::read_to_string(format!("{}/catchup.log", env.home())).unwrap();
    let row: serde_json::Value = serde_json::from_str(log.lines().next().unwrap()).unwrap();
    assert_eq!(
        row["caller_pid"],
        serde_json::json!(std::process::id()),
        "{row}"
    );
}

#[test]
fn a_relative_home_starts_a_catch_up_in_that_home_not_a_nested_copy() {
    // SIMPLE_MEMORY_HOME=relhome resolves against the hook's cwd; the child starts inside the
    // home, so it must get the absolute path or it reads and writes relhome/relhome.
    let env = Env::new("");
    let rel = env.dir.path().join("relhome");
    std::fs::create_dir_all(&rel).unwrap();
    std::fs::write(rel.join("config.toml"), "[prompt_hook]\n").unwrap();
    let (code, _, err) = env.run(
        &["hook", "prompt"],
        &payload("ok"),
        &[("SIMPLE_MEMORY_HOME", "relhome")],
    );
    assert_eq!(code, 0, "{err}");
    let (good, nested) = (rel.join("catchup.log"), rel.join("relhome/catchup.log"));
    for _ in 0..300 {
        if good.exists() || nested.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        !rel.join("relhome").exists(),
        "the child made relhome/relhome"
    );
    assert!(
        good.is_file(),
        "the catch-up child wrote no catchup.log row"
    );
    assert!(rel.join("hook/catchup.stamp").is_file());
}

#[test]
fn catch_up_interval_comes_from_config() {
    // test_catch_up_interval_comes_from_config. The hook touches the stamp before every start,
    // so the stamp mtime shows a start.
    let env = Env::new("[catch_up]\ninterval_minutes = 30\n");
    std::fs::create_dir_all(env.home() + "/hook").unwrap();
    std::fs::write(env.home() + "/hook/catchup.stamp", "").unwrap();
    env.set_stamp_age(11);
    let ten_ago = SystemTime::now() - Duration::from_secs(10 * 60);
    env.run(&["hook", "prompt"], &payload("ok"), &[]);
    assert!(env.stamp_mtime() < ten_ago);
    env.set_stamp_age(31);
    env.run(&["hook", "prompt"], &payload("ok"), &[]);
    assert!(env.stamp_mtime() > ten_ago);
    env.wait_for_children(1);
}

#[test]
fn catch_up_off_switches_start_nothing() {
    // test_catch_up_off_switches_start_nothing
    let env = Env::new(OFF);
    env.run(&["hook", "prompt"], &payload("ok"), &[]);
    std::fs::write(env.home() + "/config.toml", "[prompt_hook]\n").unwrap();
    env.run(
        &["hook", "prompt"],
        &payload("ok"),
        &[("SM_PROMPT_HOOK", "0")],
    );
    // The stamp is touched before every start, so its absence shows no start.
    assert!(!Path::new(&format!("{}/hook/catchup.stamp", env.home())).exists());
}

#[test]
fn a_skip_env_var_keeps_recall_and_starts_no_catch_up() {
    let env = Env::new(
        "[catch_up]\nskip_if_env = [\"SM_TEST_WRAPPED_RUN\"]\n[prompt_hook]\nmodel = \"none\"\n",
    );
    env.put("R6 stays reverted: narrowing prune_stale() loses old catches");
    let stamp = format!("{}/hook/catchup.stamp", env.home());
    for extra in [
        [("SM_SKIP_CATCHUP", "1")],
        [("SM_SKIP_CATCHUP", "yes")],
        [("SM_TEST_WRAPPED_RUN", "1")],
    ] {
        let (code, out, err) = env.run(
            &["hook", "prompt"],
            &payload("is R6 reverted yet or do we still wait"),
            &extra,
        );
        assert_eq!(code, 0, "{err}");
        assert!(
            out.contains("R6 stays reverted"),
            "recall still runs: {out}"
        );
        // The stamp is touched before every start, so its absence shows no start.
        assert!(!Path::new(&stamp).exists(), "{extra:?}");
    }
    // "0", "false" and "" leave the switch off: the hook starts a catch-up as before
    env.run(
        &["hook", "prompt"],
        &payload("ok"),
        &[("SM_SKIP_CATCHUP", "false"), ("SM_TEST_WRAPPED_RUN", "0")],
    );
    assert!(Path::new(&stamp).is_file());
    env.wait_for_children(1);
}

#[test]
fn catch_up_child_holds_none_of_the_hooks_stdio() {
    // The harness waits for the hook's stdout and stderr to close, and its stdin stays open while
    // anyone holds it. With the store's write lock held, the catch-up child waits on it for
    // seconds, so the hook must end and close all three while the child still runs.
    use std::io::Read;
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;
    let env = Env::new("[prompt_hook]\n");
    env.put("a row, so memory.db exists to lock");
    let lock = rusqlite::Connection::open(env.home() + "/memory.db").unwrap();
    lock.execute_batch("BEGIN IMMEDIATE").unwrap();

    // stdin is a socket: shutting our write side gives the hook its end of input, and our read
    // side sees end of file only once every copy of the hook's end has closed.
    let (mut ours, theirs) = UnixStream::pair().unwrap();
    // set before the shutdown: macOS refuses socket options on a disconnected socket
    ours.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_sm"))
        .args(["hook", "prompt"])
        .env("HOME", env.dir.path())
        .env("SIMPLE_MEMORY_HOME", env.home())
        .env_remove("SM_PROMPT_HOOK")
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .current_dir(env.dir.path())
        .stdin(OwnedFd::from(theirs))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    ours.write_all(payload("ok").as_bytes()).unwrap();
    ours.shutdown(std::net::Shutdown::Write).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    for mut pipe in [
        Box::new(child.stdout.take().unwrap()) as Box<dyn Read + Send>,
        Box::new(child.stderr.take().unwrap()),
    ] {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut sink = Vec::new();
            let _ = pipe.read_to_end(&mut sink);
            let _ = tx.send(());
        });
    }
    let log = format!("{}/catchup.log", env.home());
    for stream in ["stdout", "stderr"] {
        rx.recv_timeout(Duration::from_secs(60))
            .unwrap_or_else(|_| panic!("the hook's {stream} stayed open for 60 s"));
    }
    assert!(
        !Path::new(&log).exists(),
        "the hook's stdout and stderr closed only after the catch-up child ended"
    );
    assert_eq!(child.wait().unwrap().code(), Some(0));
    let mut rest = Vec::new();
    let held = ours.read_to_end(&mut rest).map_err(|e| e.kind());
    assert!(
        !Path::new(&log).exists(),
        "the catch-up child ended before the stdin check"
    );
    assert_eq!(held, Ok(0), "the catch-up child holds the hook's stdin");

    drop(lock);
    env.wait_for_children(1);
}

/// A `git` first on PATH that hangs: the PATH for `Env::run`.
fn hanging_git(env: &Env) -> String {
    let bin = env.dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    write_script(&bin.join("git"), "exec sleep 30");
    format!("{}:{}", bin.display(), std::env::var("PATH").unwrap())
}

fn write_script(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A home with one note the prompts match and a model that fails `after` seconds into its call.
fn late_failing_model(after: f64) -> Env {
    let env = Env::new("");
    let model = env.dir.path().join("late-claude.sh");
    // it names its programs, as a test's PATH may hold none
    write_script(
        &model,
        &format!("/bin/cat >/dev/null\n/bin/sleep {after}\nexit 1"),
    );
    std::fs::write(
        env.home() + "/config.toml",
        format!(
            "{OFF}[prompt_hook]\nclaude_bin = \"{}\"\ntimeout = 11.5\n",
            model.display()
        ),
    )
    .unwrap();
    env.put("R6 stays reverted: narrowing prune_stale() loses old catches");
    env
}

/// The newest hook.log row, after one `sm hook prompt` run that printed nothing.
fn quiet_hook_row(env: &Env, path: &str) -> serde_json::Value {
    let (out, row) = hook_row(env, "does R6 revert still hold for us right now", path);
    assert_eq!(out, "");
    row
}

/// What one `sm hook prompt` run printed, and its hook.log row; the run exits 0 with no stderr.
fn hook_row(env: &Env, prompt: &str, path: &str) -> (String, serde_json::Value) {
    let (code, out, err) = env.run(&["hook", "prompt"], &payload(prompt), &[("PATH", path)]);
    assert_eq!((code, err.as_str()), (0, ""));
    let log = std::fs::read_to_string(env.home() + "/hook.log").unwrap();
    (
        out,
        serde_json::from_str(log.lines().last().unwrap()).unwrap(),
    )
}

#[test]
fn a_hanging_git_in_the_local_fallback_gets_only_the_time_left() {
    // The repo lookup before the model takes git's own 2 s, the model fails 8.5 s later, and the
    // lookup after it has 1.5 s of the 12 s budget left.
    let env = late_failing_model(8.5);
    let path = hanging_git(&env);
    let row = quiet_hook_row(&env, &path);
    assert_eq!(
        (&row["path"], &row["fallback"], &row["local_error"]),
        (
            &serde_json::json!("local"),
            &serde_json::json!("error"),
            &serde_json::json!("budget")
        )
    );
    let ms = row["ms"].as_i64().unwrap();
    assert!(ms < 12_250, "{ms}");
}

#[test]
fn a_hanging_git_with_time_left_gets_its_own_2_s_and_the_hook_goes_on() {
    let env = Env::new(&format!("{OFF}[prompt_hook]\nmodel = \"none\"\n"));
    let path = hanging_git(&env);
    let row = quiet_hook_row(&env, &path);
    assert_eq!(
        (&row["path"], &row["fallback"], &row["local_error"]),
        (
            &serde_json::json!("local"),
            &serde_json::json!("off"),
            &serde_json::Value::Null
        )
    );
    let git_ms = row["git_ms"].as_i64().unwrap();
    assert!((1900..2600).contains(&git_ms), "{git_ms}");
    // the local search's store time holds its repo lookup
    let db_ms = row["db_ms"].as_i64().unwrap();
    assert!(db_ms >= git_ms, "{db_ms} {git_ms}");
}

#[test]
fn a_git_that_answers_after_the_deadline_is_used_and_the_fallback_injects() {
    // The model outlives the budget, so its call times out at the deadline and the local
    // fallback's git call starts after it. Like the store's 1 ms try, git gets one 100 ms try.
    let env = Env::new("");
    let model = env.dir.path().join("hung-claude.sh");
    write_script(&model, "exec sleep 30");
    std::fs::write(
        env.home() + "/config.toml",
        format!(
            "{OFF}[prompt_hook]\nclaude_bin = \"{}\"\ntimeout = 20\n",
            model.display()
        ),
    )
    .unwrap();
    // nine items: four words held by one of them clear the local floor, 4 * ln(9) = 8.8 >= 8.0
    env.put("the loader retry fails on flaky disks");
    for n in 1..=8 {
        env.put(&format!(
            "filler note number {n} about kettles and teapots {n}"
        ));
    }
    let held = env.dir.path().join("reference.db");
    let holder = rusqlite::Connection::open(&held).unwrap();
    holder
        .execute_batch("CREATE TABLE t (x); BEGIN IMMEDIATE")
        .unwrap();
    let reference = busy_reference(&held, 12_000);
    let (out, row) = hook_row(
        &env,
        "why does the loader retry fail on flaky disks today",
        &std::env::var("PATH").unwrap(),
    );
    let reference_ms = (reference.join().unwrap() * 1000.0) as i64;
    drop(holder);
    assert!(
        out.contains("the loader retry fails on flaky disks"),
        "{out}"
    );
    assert_eq!(
        (&row["path"], &row["fallback"], &row["local_error"]),
        (
            &serde_json::json!("local"),
            &serde_json::json!("timeout"),
            &serde_json::Value::Null
        )
    );
    assert_eq!(row["ids"].as_array().map(Vec::len), Some(1));
    // The hanging-git bound plus the 100 ms try, plus a quarter of the busy handler's stretch
    // in a 12 s wait beside the hook, as in the lib's exclusive-lock test (12 364 to 12 469 ms
    // failed a bare 12 350 at load 31). On this host that stretch is about the same idle and
    // under owner load (12 s took 12 694 to 12 886 ms), so the bound sits near 12 520 to
    // 12 570 ms either way: a fixed allowance of about 0.2 s that does not grow with load. The
    // smallest extra wait it catches is about 0.5 s; a full 2 s wait for the late git fails it
    // by about 1.5 s.
    let ms = row["ms"].as_i64().unwrap();
    let bound = 12_350 + (reference_ms - 12_000) / 4;
    assert!(ms < bound, "{ms} {bound} {reference_ms}");
}

#[test]
fn a_git_that_cannot_start_near_the_deadline_is_no_budget() {
    // With no git on PATH the call fails at once, inside its 1.5 s: the repo stays unassigned and
    // the local fallback's query runs.
    let env = late_failing_model(10.5);
    let empty = env.dir.path().join("empty-bin");
    std::fs::create_dir(&empty).unwrap();
    let (_, row) = hook_row(
        &env,
        "does R6 revert still hold for us right now",
        &empty.to_string_lossy(),
    );
    assert_eq!(
        (&row["path"], &row["fallback"], &row["local_error"]),
        (
            &serde_json::json!("local"),
            &serde_json::json!("error"),
            &serde_json::Value::Null
        )
    );
}

/// The hook's context in the Claude Code shape and in the agy shape, each run checked for exit 0.
fn contexts(env: &Env, prompt: &str) -> (serde_json::Value, serde_json::Value, String) {
    let (code, out, err) = env.run(&["hook", "prompt"], &payload(prompt), &[]);
    assert_eq!(code, 0);
    let claude = serde_json::from_str::<serde_json::Value>(&out).unwrap();
    let agy_payload = serde_json::json!({"lastUserInput": prompt}).to_string();
    let (code, out, _) = env.run(&["hook", "prompt", "--agy"], &agy_payload, &[]);
    assert_eq!(code, 0);
    (claude, serde_json::from_str(&out).unwrap(), err)
}

fn claude_context(text: &str) -> serde_json::Value {
    serde_json::json!({"hookSpecificOutput": {
        "hookEventName": "UserPromptSubmit", "additionalContext": text}})
}

#[test]
fn a_config_that_does_not_load_turns_recall_off_with_one_line_in_both_shapes() {
    let env = Env::new("");
    let cfg = format!("{}/config.toml", env.home());
    for (config, why) in [
        (
            "[upkeep]\ntasklog_roots = 5\n",
            "upkeep.tasklog_roots must be a list, for example []",
        ),
        (
            "[prompt_hook]\n[prompt_hook]\n",
            "line 2, column 2: [prompt_hook] is declared twice; keep one header and put the keys under it; fix the line, then run sm config",
        ),
        (
            "[prompt_hook]\nlimit = 4x\n",
            "line 2, column 9: string values must be quoted, expected literal string; fix the line, then run sm config",
        ),
    ] {
        std::fs::write(&cfg, config).unwrap();
        let line = format!("sm recall is off: {cfg}: {why}");
        let (claude, agy, err) = contexts(&env, "is R6 reverted yet or do we still wait");
        assert_eq!(err, format!("sm hook: {cfg}: {why}\n"));
        assert_eq!(claude, claude_context(&line));
        assert_eq!(
            agy,
            serde_json::json!({"injectSteps": [{"ephemeralMessage": line}]})
        );
    }
}

/// A `scope:` word in the default bias must name a `[scopes]` path, as a query resolves it: one
/// that names none turns recall off with one line; a known path, a parent path the table implies,
/// and no scope word at all leave recall on.
#[test]
fn a_default_bias_scope_that_names_no_scopes_path_turns_recall_off() {
    let base = format!("{OFF}[prompt_hook]\nmodel = \"none\"\nlocal_min_idf = 0.0\n");
    let env = Env::new(&format!(
        "{base}[scopes]\nacme = [\"GLX\"]\n[query]\ndefault_bias = [\"recency\", \"scope:acmee\"]\n"
    ));
    env.put("Redis eviction policy is allkeys-lru on the cluster");
    let prompt = "what redis eviction policy do we use on the cluster";
    let line = format!(
        "sm recall is off: {}/config.toml: [query] default_bias: unknown scope: acmee; known: acme",
        env.home()
    );
    let (claude, agy, _) = contexts(&env, prompt);
    assert_eq!(claude, claude_context(&line));
    assert_eq!(
        agy,
        serde_json::json!({"injectSteps": [{"ephemeralMessage": line}]})
    );
    let log = std::fs::read_to_string(format!("{}/hook.log", env.home())).unwrap();
    let rows: Vec<serde_json::Value> = log
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(rows.len(), 2);
    assert!(
        rows[0]["local_error"]
            .as_str()
            .unwrap()
            .contains("unknown scope: acmee; known: acme"),
        "{log}"
    );
    for config in [
        "[scopes]\nacme = [\"GLX\"]\n[query]\ndefault_bias = [\"recency\", \"scope:acme\"]\n",
        "[scopes]\n\"acme/web\" = [\"GLX\"]\n[query]\ndefault_bias = \"recency, scope:acme\"\n",
        "[query]\ndefault_bias = [\"recency\", \"decided\"]\n",
    ] {
        std::fs::write(
            format!("{}/config.toml", env.home()),
            format!("{base}{config}"),
        )
        .unwrap();
        let (claude, agy, err) = contexts(&env, prompt);
        let text = claude["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap();
        assert!(
            text.contains("allkeys-lru") && !text.contains("recall is off"),
            "{config}: {text}"
        );
        assert!(
            !agy.to_string().contains("recall is off"),
            "{config}: {agy}"
        );
        assert_eq!(err, "", "{config}");
    }
}

#[test]
fn a_refused_default_bias_turns_recall_off_with_one_line_and_keeps_the_log_row() {
    let env = Env::new(&format!(
        "{OFF}[prompt_hook]\nmodel = \"none\"\n[query]\ndefault_bias = [\"recency\", \"decisions\"]\n"
    ));
    env.put("Kafka consumer lag alert threshold is 5000 messages");
    let line = format!(
        "sm recall is off: {}/config.toml: [query] default_bias: Invalid bias 'decisions'; expected one of recency, relevance, executed, verified, decided, client-stated, derived, assumed, prior, planned, fact, decision, learning, episode, task, handoff, or scope:<path>",
        env.home()
    );
    let (claude, agy, _) = contexts(&env, "what is the kafka consumer lag alert threshold");
    assert_eq!(claude, claude_context(&line));
    assert_eq!(
        agy,
        serde_json::json!({"injectSteps": [{"ephemeralMessage": line}]})
    );
    let log = std::fs::read_to_string(format!("{}/hook.log", env.home())).unwrap();
    let rows: Vec<serde_json::Value> = log
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(rows.len(), 2);
    assert!(
        rows[0]["local_error"]
            .as_str()
            .unwrap()
            .starts_with("ValueError: [query] default_bias: Invalid bias 'decisions'"),
        "{log}"
    );
}

#[test]
fn hook_prompt_sanitizes_lone_high_and_low_surrogates_and_still_recalls() {
    let env = Env::new(&format!(
        "{OFF}[prompt_hook]\nmodel = \"none\"\nlocal_min_idf = 0.0\n"
    ));
    env.put("Zebra loader retry policy keeps three attempts");
    // Exact minimal DOD inputs (short, so needs_recall skips cleanly with exit 0 and no error):
    for raw in [r#"{"prompt":"a\ud83dz"}"#, r#"{"prompt":"a\udc80z"}"#] {
        let (code, out, err) = env.run(&["hook", "prompt"], raw, &[]);
        assert_eq!((code, out.as_str(), err.as_str()), (0, "", ""), "{raw}");
    }
    // Same lone high (\ud83d) and low (\udc80) surrogates inside a recallable prompt:
    for raw in [
        r#"{"prompt":"a\ud83dz zebra loader retry","cwd":"/nonexistent-sm-r2"}"#,
        r#"{"prompt":"a\udc80z zebra loader retry","cwd":"/nonexistent-sm-r2"}"#,
    ] {
        let (code, out, err) = env.run(&["hook", "prompt"], raw, &[]);
        assert_eq!(code, 0, "raw={raw} err={err}");
        assert_eq!(err, "", "raw={raw}");
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        let ctx = v["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap();
        assert!(
            ctx.contains("Zebra loader retry policy"),
            "raw={raw} ctx={ctx}"
        );
    }
}

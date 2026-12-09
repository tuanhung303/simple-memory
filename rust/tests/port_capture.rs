//! Port of the Python capture tests (simple-memory main 555b8f2): session cards on fixture
//! transcripts. Inputs and expected values follow the Python test. The Python FakeClaude runner
//! is a stub `claude` shell script set as `[prompt_hook] claude_bin`; it records argv, env, cwd
//! and stdin per call (the Python test reads the same fields from `fake.calls`).
mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, UNIX_EPOCH};

use serde_json::{Value, json};
use simple_memory::config::load_config_value;
use simple_memory::core::item::{Item, epoch_to_as_of};
use simple_memory::service::capture::{CaptureResult, capture_sessions_val, run};
use simple_memory::sources::transcript::{SessionScan, scan_transcript};
use simple_memory::store::items::put_items_batch;

const NOW: f64 = 1_800_000_000.0;
const HOUR: f64 = 3600.0;
const SID_A: &str = "aaaaaaaa-1111-4111-8111-000000000001";
const SID_B: &str = "bbbbbbbb-2222-4222-8222-000000000002";
const SID_C: &str = "cccccccc-3333-4333-8333-000000000003";
const CARD_ANSWER: &str = "Alpha parser fixed and pushed\n\
- Done: Fixed the parser in src/alpha.py and pushed abc1234.\n\
- Decided: Keep the old flag.\n\
- Open: Docs still name the old flag.\n";

// ---------------------------------------------------------------- transcript rows

fn user(content: Value, extra: Value) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("type".into(), json!("user"));
    m.insert("isSidechain".into(), json!(false));
    m.insert(
        "message".into(),
        json!({"role": "user", "content": content}),
    );
    if let Value::Object(e) = extra {
        m.extend(e);
    }
    Value::Object(m)
}

fn ask(text: &str, extra: Value) -> Value {
    user(json!(text), extra)
}

fn assistant(blocks: Value, extra: Value) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("type".into(), json!("assistant"));
    m.insert("isSidechain".into(), json!(false));
    m.insert(
        "message".into(),
        json!({"role": "assistant", "content": blocks}),
    );
    if let Value::Object(e) = extra {
        m.extend(e);
    }
    Value::Object(m)
}

fn commit_pair(tool_id: &str, result: &str, is_error: bool) -> Vec<Value> {
    vec![
        assistant(
            json!([{"type": "tool_use", "id": tool_id, "name": "Bash", "input": {"command": "git commit -m 'fix parser'"}}]),
            json!({}),
        ),
        user(
            json!([{"type": "tool_result", "tool_use_id": tool_id, "content": result, "is_error": is_error}]),
            json!({}),
        ),
    ]
}

fn set_mtime(path: &Path, t: f64) {
    let f = std::fs::File::options().write(true).open(path).unwrap();
    f.set_modified(UNIX_EPOCH + Duration::from_secs_f64(t))
        .unwrap();
}

fn write_rows(path: &Path, rows: &[Value], mtime: f64) -> PathBuf {
    let text: String = rows
        .iter()
        .map(|r| format!("{}\n", serde_json::to_string(r).unwrap()))
        .collect();
    common::write(path, &text);
    set_mtime(path, mtime);
    path.to_path_buf()
}

fn work_rows(cwd: &Path, prompts: usize) -> Vec<Value> {
    work_rows_at(cwd, prompts, "2027-01-15T08:00:00.000Z", "alpha parser")
}

/// `prompts` owner prompts "step N of the <work> work" and replies, every row at `ts`.
fn work_rows_at(cwd: &Path, prompts: usize, ts: &str, work: &str) -> Vec<Value> {
    let mut rows = vec![json!({"type": "permission-mode", "permissionMode": "default"})];
    for n in 0..prompts {
        rows.push(ask(
            &format!("step {n} of the {work} work"),
            json!({"cwd": cwd.to_str().unwrap(), "timestamp": ts, "turnOrigin": "human"}),
        ));
        rows.push(assistant(
            json!([{"type": "text", "text": format!("Done with step {n}.")}]),
            json!({"cwd": cwd.to_str().unwrap(), "timestamp": ts}),
        ));
    }
    rows
}

// ---------------------------------------------------------------- the env fixture

struct Env {
    _d: tempfile::TempDir,
    tmp: PathBuf,
    repo: PathBuf,
    root: PathBuf,
    home: PathBuf,
    project: PathBuf,
    stub: PathBuf,
}

/// One `claude` call as the stub saw it.
struct Call {
    /// argv after the binary.
    args: Vec<String>,
    hook: String,
    traffic: String,
    cwd: String,
    stdin: String,
}

impl Env {
    fn new() -> Env {
        let d = tempfile::tempdir().unwrap();
        let tmp = std::fs::canonicalize(d.path()).unwrap();
        let repo = tmp.join("alpha");
        std::fs::create_dir_all(&repo).unwrap();
        common::git(&["init", "-q", repo.to_str().unwrap()]);
        let root = tmp.join("projects");
        let home = tmp.join("home");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let stub = tmp.join("stub");
        std::fs::create_dir_all(stub.join("calls")).unwrap();
        let script = format!(
            "#!/bin/sh\nd='{d}'\nn=$$\n\
             printf '%s\\0' \"$@\" > \"$d/calls/$n.args\"\n\
             printf '%s' \"${{SM_PROMPT_HOOK-<unset>}}\" > \"$d/calls/$n.hook\"\n\
             printf '%s' \"${{CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC-<unset>}}\" > \"$d/calls/$n.traffic\"\n\
             pwd -P > \"$d/calls/$n.cwd\"\n\
             cat > \"$d/calls/$n.stdin\"\n\
             cat \"$d/answer\"\n\
             rc=$(cat \"$d/rc\")\n\
             if [ \"$rc\" != 0 ]; then echo boom >&2; fi\n\
             exit \"$rc\"\n",
            d = stub.display()
        );
        let bin = stub.join("claude");
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let env = Env {
            _d: d,
            tmp,
            repo,
            root: root.clone(),
            home,
            project: root.join("-tmp-alpha"),
            stub,
        };
        env.answer(CARD_ANSWER, 0);
        env
    }

    /// FakeClaude(stdout, returncode).
    fn answer(&self, stdout: &str, rc: i32) {
        std::fs::write(self.stub.join("answer"), stdout).unwrap();
        std::fs::write(self.stub.join("rc"), rc.to_string()).unwrap();
    }

    fn home_str(&self) -> &str {
        self.home.to_str().unwrap()
    }

    /// config.toml with the capture root and the stub, plus `capture_extra` lines under
    /// `[capture]` and `other` sections; the cfg `load_config_value` gives.
    fn cfg_with(&self, capture_extra: &str, other: &str) -> toml::Value {
        self.write_config(capture_extra, other, Some(&self.stub.join("claude")));
        load_config_value(Some(self.home_str())).unwrap()
    }

    fn cfg(&self) -> toml::Value {
        self.cfg_with("", "")
    }

    fn write_config(&self, capture_extra: &str, other: &str, claude_bin: Option<&Path>) {
        let bin = claude_bin
            .map(|b| format!("[prompt_hook]\nclaude_bin = \"{}\"\n", b.display()))
            .unwrap_or_default();
        // agy stays off unless the test sets it: the default agy_root is under the real HOME
        let agy = if capture_extra.contains("agy_root") {
            ""
        } else {
            "agy_root = \"\"\n"
        };
        // OMP too: the default omp_root is under the real HOME
        let omp = if capture_extra.contains("omp_root") {
            ""
        } else {
            "omp_root = \"\"\n"
        };
        let text = format!(
            "[capture]\nroot = \"{}\"\n{agy}{omp}{capture_extra}\n{bin}{other}",
            self.root.display()
        );
        common::write(&self.home.join("config.toml"), &text);
    }

    fn capture(&self, cfg: &toml::Value, now: f64) -> CaptureResult {
        capture_sessions_val(Some(self.home_str()), cfg, false, None, None, Some(now)).unwrap()
    }

    fn calls(&self) -> Vec<Call> {
        let dir = self.stub.join("calls");
        let mut out = Vec::new();
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|x| x == "args") {
                let read = |ext: &str| std::fs::read_to_string(p.with_extension(ext)).unwrap();
                let raw = std::fs::read(&p).unwrap();
                let body = raw.strip_suffix(&[0u8]).unwrap_or(&raw);
                let args = body
                    .split(|b| *b == 0)
                    .map(|a| String::from_utf8(a.to_vec()).unwrap())
                    .collect();
                out.push(Call {
                    args,
                    hook: read("hook"),
                    traffic: read("traffic"),
                    cwd: read("cwd").trim_end().to_string(),
                    stdin: read("stdin"),
                });
            }
        }
        out
    }

    fn transcript(&self, sid: &str, rows: &[Value], mtime: f64) -> PathBuf {
        write_rows(&self.project.join(format!("{sid}.jsonl")), rows, mtime)
    }
}

#[derive(Debug, PartialEq)]
struct Card {
    repo: String,
    kind: String,
    title: String,
    body: String,
    refs: String,
    tags: String,
    source: String,
    tag: String,
    evidence: String,
    as_of: String,
}

fn cards(home: &Path) -> Vec<Card> {
    let conn = common::open(home);
    let mut stmt = conn
        .prepare(
            "SELECT repo, kind, title, body, refs, tags, source, tag, evidence, as_of FROM items \
             WHERE source LIKE 'session:%' ORDER BY source",
        )
        .unwrap();
    stmt.query_map([], |r| {
        let s = |i: usize| r.get::<_, Option<String>>(i).map(Option::unwrap_or_default);
        Ok(Card {
            repo: s(0)?,
            kind: s(1)?,
            title: s(2)?,
            body: s(3)?,
            refs: s(4)?,
            tags: s(5)?,
            source: s(6)?,
            tag: s(7)?,
            evidence: s(8)?,
            as_of: s(9)?,
        })
    })
    .unwrap()
    .collect::<rusqlite::Result<Vec<_>>>()
    .unwrap()
}

/// One superseded task item that covers a session up to `NOW`.
fn store(home: &Path, source: &str, evidence: &str) {
    let ts = epoch_to_as_of(NOW).unwrap();
    store_at(home, source, evidence, &ts);
}

fn store_at(home: &Path, source: &str, evidence: &str, as_of: &str) {
    let conn = common::open(home);
    let item = Item {
        source: source.into(),
        evidence: evidence.into(),
        as_of: as_of.into(),
        ..Item::bare("m_X", "alpha", "task", "t", "b", "derived")
    }
    .post_init();
    let res = put_items_batch(&conn, &[item], false).unwrap();
    assert!(res.5.is_empty(), "store failed: {:?}", res.5);
    conn.execute("UPDATE items SET status = 'superseded'", [])
        .unwrap();
}

fn n(res: &CaptureResult, key: &str) -> i64 {
    res.counts[key]
}

fn sources(home: &Path) -> Vec<String> {
    cards(home).into_iter().map(|c| c.source).collect()
}

fn scan(dir: &Path, rows: &[Value]) -> SessionScan {
    let path = write_rows(&dir.join("p").join(format!("{SID_A}.jsonl")), rows, NOW);
    scan_transcript(&path, 30000, None).unwrap()
}

// ---------------------------------------------------------------- scan_transcript

#[test]
fn owner_prompt_count_ignores_reminders_tool_results_command_output_and_meta() {
    let d = tempfile::tempdir().unwrap();
    let rows = vec![
        ask(
            "First real ask\nsecond line",
            json!({"turnOrigin": "human"}),
        ),
        user(
            json!([{"type": "text", "text": "<system-reminder>ctx</system-reminder>\nSecond ask"}]),
            json!({}),
        ),
        ask(
            "<system-reminder>only a reminder</system-reminder>",
            json!({}),
        ),
        ask(
            "<task-notification>lane done</task-notification>",
            json!({"turnOrigin": "task_notification"}),
        ),
        user(
            json!([{"type": "tool_result", "tool_use_id": "t1", "content": "ok"}]),
            json!({}),
        ),
        ask(
            "<local-command-stdout>output</local-command-stdout>",
            json!({}),
        ),
        ask("<command-name>/clear</command-name>", json!({})),
        ask("<bash-stdout>ls</bash-stdout>", json!({})),
        ask(
            "Caveat: The messages below were generated by the user while running local commands.",
            json!({}),
        ),
        ask("Skill text loaded", json!({"isMeta": true})),
        ask(
            "This session is being continued from a previous conversation.",
            json!({"isCompactSummary": true}),
        ),
        ask("a lane prompt", json!({"isSidechain": true})),
        ask("peer message", json!({"turnOrigin": "peer"})),
        ask("Third ask, plain", json!({})),
    ];
    let s = scan(d.path(), &rows);
    assert_eq!(s.prompts, 3);
    assert_eq!(s.first_prompt, "First real ask\nsecond line");
    assert_eq!(
        s.dialogue,
        [
            "Owner: First real ask\nsecond line",
            "Owner: Second ask",
            "Owner: Third ask, plain"
        ]
    );
}

#[test]
fn commit_counts_only_successful_results_and_reads_sha_and_subject() {
    let d = tempfile::tempdir().unwrap();
    let mut rows = Vec::new();
    rows.extend(commit_pair(
        "c1",
        "[main abc1234] fix parser\n 1 file changed",
        false,
    ));
    rows.extend(commit_pair(
        "c2",
        "On branch main\nnothing to commit, working tree clean",
        false,
    ));
    rows.extend(commit_pair("c3", "error: hook failed", true));
    rows.extend(commit_pair(
        "c4",
        "[feat (root-commit) 0123abcd] first commit",
        false,
    ));
    rows.push(assistant(json!([{"type": "tool_use", "id": "l1", "name": "Bash", "input": {"command": "git log -1 --oneline"}}]), json!({})));
    rows.push(user(
        json!([{"type": "tool_result", "tool_use_id": "l1", "content": "[main 9876fed] older"}]),
        json!({}),
    ));
    let s = scan(d.path(), &rows);
    assert_eq!(s.commits, 2);
    assert_eq!(s.shas, ["abc1234", "0123abcd"]);
    assert_eq!(s.commit_subjects, ["fix parser", "first commit"]);
}

#[test]
fn dialogue_keeps_start_and_end_within_the_cap() {
    let d = tempfile::tempdir().unwrap();
    let rows: Vec<Value> = (0..10)
        .map(|k| {
            ask(
                &format!("ask {k} {}", "x".repeat(90)),
                json!({"turnOrigin": "human"}),
            )
        })
        .collect();
    // Each line "Owner: ask N " + 90 x is 103 characters; half the cap is 250, so the start
    // keeps 2 lines (206) and the end keeps the last 2.
    let path = write_rows(
        &d.path().join("p").join(format!("{SID_A}.jsonl")),
        &rows,
        NOW,
    );
    let s = scan_transcript(&path, 500, None).unwrap();
    let heads: Vec<String> = s
        .dialogue
        .iter()
        .map(|l| l.chars().take(12).collect())
        .collect();
    assert_eq!(
        heads,
        [
            "Owner: ask 0",
            "Owner: ask 1",
            "[...]",
            "Owner: ask 8",
            "Owner: ask 9"
        ]
    );
}

#[test]
fn commit_dry_run_and_no_changes_result_are_not_commits() {
    let d = tempfile::tempdir().unwrap();
    let mut rows = vec![
        assistant(
            json!([{"type": "tool_use", "id": "d1", "name": "Bash", "input": {"command": "git commit --dry-run -m x"}}]),
            json!({}),
        ),
        user(
            json!([{"type": "tool_result", "tool_use_id": "d1", "content": "[main abc1234] x"}]),
            json!({}),
        ),
    ];
    rows.extend(commit_pair(
        "c1",
        "no changes added to commit (use \"git add\")",
        false,
    ));
    assert_eq!(scan(d.path(), &rows).commits, 0);
}

// ---------------------------------------------------------------- capture_sessions

#[test]
fn card_from_haiku_has_the_frozen_shape() {
    let env = Env::new();
    let mut rows = work_rows(&env.repo, 5);
    rows.extend(commit_pair("c1", "[main abc1234] fix parser", false));
    rows.push(assistant(json!([{"type": "tool_use", "id": "w1", "name": "Write", "input": {"file_path": "/w/src/alpha.py"}}]), json!({})));
    rows.push(assistant(
        json!([{"type": "text", "text": "Logged 20270115-080000-aaaaaaaa-alpha-fix-1a2b. \
                 Resumed from 20270114-070000-dddddddd-4444-4444-8444-000000000004.md."}]),
        json!({}),
    ));
    let path = env.transcript(SID_A, &rows, NOW - 2.0 * HOUR);
    let res = env.capture(&env.cfg(), NOW);
    assert_eq!((n(&res, "carded"), n(&res, "plain")), (1, 0));
    assert_eq!(
        res.by_repo
            .iter()
            .map(|(k, v)| (k.as_str(), *v))
            .collect::<Vec<_>>(),
        [("alpha", 1)]
    );
    let got = cards(&env.home);
    assert_eq!(got.len(), 1);
    let card = &got[0];
    assert_eq!(card.repo, "alpha");
    assert_eq!(card.kind, "episode");
    assert_eq!(card.tag, "derived");
    assert_eq!(card.tags, "session-card");
    assert_eq!(card.source, format!("session:{SID_A}"));
    assert_eq!(card.evidence, path.to_str().unwrap());
    let now_iso = epoch_to_as_of(NOW).unwrap();
    assert_eq!(card.as_of, now_iso);
    assert_eq!(card.title, "Alpha parser fixed and pushed");
    assert_eq!(
        card.body,
        format!(
            "- Done: Fixed the parser in src/alpha.py and pushed abc1234.\n\
             - Decided: Keep the old flag.\n\
             - Open: Docs still name the old flag.\n\n\
             Session {SID_A}: owner prompts 5, commits 1, last active {now_iso}."
        )
    );
    let refs: Vec<&str> = card.refs.split_whitespace().collect();
    assert_eq!(
        refs[..3],
        [
            "abc1234",
            "20270115-080000-aaaaaaaa-alpha-fix-1a2b",
            "/w/src/alpha.py"
        ]
    );
    assert!(
        !refs
            .iter()
            .any(|r| r.starts_with("20270114-070000-dddddddd"))
    );
    let calls = env.calls();
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(
        call.args[..call.args.len() - 1],
        [
            "-p",
            "--model",
            "haiku",
            "--setting-sources",
            "",
            "--strict-mcp-config",
            "--settings",
            "{\"disableAllHooks\":true}",
            "--no-session-persistence",
            "--tools",
            "",
            "--system-prompt"
        ]
    );
    assert_eq!(call.hook, "0");
    assert_eq!(call.cwd, env.home.to_str().unwrap());
    assert!(
        call.stdin
            .starts_with("Owner: step 0 of the alpha parser work\n\nAgent: Done with step 0."),
        "{}",
        call.stdin
    );
}

/// `sm import sessions` as a user runs it, with the inherited variable set or removed.
fn sessions_with_traffic_var(env: &Env, inherited: Option<&str>) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sm"));
    cmd.args(["import", "sessions"])
        .env("HOME", &env.tmp)
        .env("SIMPLE_MEMORY_HOME", &env.home)
        .env_remove("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC");
    if let Some(v) = inherited {
        cmd.env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", v);
    }
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn card_call_turns_off_nonessential_claude_traffic() {
    for inherited in [None, Some("0")] {
        let env = Env::new();
        env.write_config("", "", Some(&env.stub.join("claude")));
        let now = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs_f64();
        env.transcript(SID_A, &work_rows(&env.repo, 5), now - 2.0 * HOUR);
        sessions_with_traffic_var(&env, inherited);
        let calls = env.calls();
        assert_eq!(calls.len(), 1, "inherited {inherited:?}");
        assert_eq!(calls[0].traffic, "1", "inherited {inherited:?}");
    }
}

#[test]
fn haiku_failure_writes_a_plain_card() {
    // (id, FakeClaude stdout, returncode)
    for (id, stdout, rc) in [
        ("claude-error", CARD_ANSWER, 1),
        ("no-bullets", "I cannot summarize this.\n", 0),
    ] {
        let env = Env::new();
        env.answer(stdout, rc);
        let mut rows = vec![ask(
            "Fix the alpha parser\nthen push",
            json!({"cwd": env.repo.to_str().unwrap(), "turnOrigin": "human", "timestamp": "2027-01-15T08:00:00Z"}),
        )];
        rows.extend(commit_pair("c1", "[main abc1234] fix parser", false));
        rows.push(assistant(json!([{"type": "tool_use", "id": "w1", "name": "Edit", "input": {"file_path": "/w/src/alpha.py"}}]), json!({})));
        env.transcript(SID_A, &rows, NOW - 2.0 * HOUR);
        let res = env.capture(&env.cfg(), NOW);
        assert_eq!((n(&res, "carded"), n(&res, "plain")), (1, 1), "{id}");
        let got = cards(&env.home);
        assert_eq!(got.len(), 1, "{id}");
        assert_eq!(got[0].title, "Fix the alpha parser", "{id}");
        let lines: Vec<&str> = got[0].body.lines().take(2).collect();
        assert_eq!(
            lines,
            ["- Commit: fix parser", "- Wrote: /w/src/alpha.py"],
            "{id}"
        );
    }
}

#[test]
fn headless_session_is_skipped() {
    let env = Env::new();
    let mut rows = vec![ask(
        "Summarize the repo",
        json!({"turnOrigin": "sdk", "cwd": env.repo.to_str().unwrap()}),
    )];
    rows.extend(commit_pair("c1", "[main abc1234] fix parser", false));
    env.transcript(SID_A, &rows, NOW - 2.0 * HOUR);
    let res = env.capture(&env.cfg(), NOW);
    assert_eq!((n(&res, "headless"), n(&res, "carded")), (1, 0));
    assert!(cards(&env.home).is_empty());
}

#[test]
fn light_session_without_commit_is_skipped_and_one_commit_is_enough() {
    let env = Env::new();
    env.transcript(SID_A, &work_rows(&env.repo, 4), NOW - 2.0 * HOUR);
    let mut one_commit = work_rows(&env.repo, 1);
    one_commit.extend(commit_pair("c1", "[main abc1234] fix parser", false));
    env.transcript(SID_B, &one_commit, NOW - 3.0 * HOUR);
    let res = env.capture(&env.cfg(), NOW);
    assert_eq!((n(&res, "light"), n(&res, "carded")), (1, 1));
    assert_eq!(sources(&env.home), [format!("session:{SID_B}")]);
}

#[test]
fn files_under_subagents_are_skipped() {
    let env = Env::new();
    write_rows(
        &env.project
            .join(SID_A)
            .join("subagents")
            .join("agent-a1.jsonl"),
        &work_rows(&env.repo, 5),
        NOW - 2.0 * HOUR,
    );
    let res = env.capture(&env.cfg(), NOW);
    assert_eq!(n(&res, "scanned"), 0);
    assert!(cards(&env.home).is_empty());
}

#[test]
fn covered_session_is_skipped() {
    let cases = [
        (
            "task-sid8",
            format!("task:20270115-080000-{}-alpha-fix-1a2b", &SID_A[..8]),
            String::new(),
        ),
        (
            "handoff-id",
            format!("handoff:20270115-080000-{SID_A}.md"),
            String::new(),
        ),
        (
            "evidence-id",
            String::new(),
            format!("transcript {SID_A} line 40"),
        ),
        ("session-source", format!("session:{SID_A}"), String::new()),
    ];
    for (id, source, evidence) in cases {
        let env = Env::new();
        store(&env.home, &source, &evidence);
        env.transcript(SID_A, &work_rows(&env.repo, 5), NOW - 2.0 * HOUR);
        let res = env.capture(&env.cfg(), NOW);
        assert_eq!((n(&res, "covered"), n(&res, "carded")), (1, 0), "{id}");
    }
}

#[test]
fn sid8_inside_a_longer_hex_run_does_not_cover() {
    let env = Env::new();
    store(
        &env.home,
        &format!("task:20270115-080000-{}0123-alpha-1a2b", &SID_A[..8]),
        "",
    );
    env.transcript(SID_A, &work_rows(&env.repo, 5), NOW - 2.0 * HOUR);
    let res = env.capture(&env.cfg(), NOW);
    assert_eq!((n(&res, "covered"), n(&res, "carded")), (0, 1));
}

#[test]
fn session_that_ran_sm_put_is_covered() {
    for place in ["main", "lane"] {
        let env = Env::new();
        let put = assistant(
            json!([{"type": "tool_use", "id": "p1", "name": "Bash", "input": {"command": "sm put --kind fact --tag decided 'x'"}}]),
            json!({}),
        );
        let mut rows = work_rows(&env.repo, 5);
        if place == "main" {
            rows.push(put);
        } else {
            write_rows(
                &env.project
                    .join(SID_A)
                    .join("subagents")
                    .join("agent-a1.jsonl"),
                &[put],
                NOW - 3.0 * HOUR,
            );
        }
        env.transcript(SID_A, &rows, NOW - 2.0 * HOUR);
        let res = env.capture(&env.cfg(), NOW);
        assert_eq!((n(&res, "covered"), n(&res, "carded")), (1, 0), "{place}");
    }
}

/// D1 (freshness audit, 2026-11-06): a session whose only put printed help, wrote to a scratch
/// home or failed stored nothing in the store, so it still gets a card. A put whose result is
/// not an error still covers.
#[test]
fn sm_put_that_stores_nothing_does_not_cover() {
    let cases = [
        ("help", "sm put --help", None),
        ("short-help", "cd /w && sm put -h", None),
        (
            "scratch-home",
            "HOME=/s SIMPLE_MEMORY_HOME=/s/.simple-memory sm put --kind fact 'x'",
            None,
        ),
        ("scratch-sm-home", "SIMPLE_MEMORY_HOME=/s sm put 'x'", None),
        ("error", "sm put --kind fact 'x'", Some(true)),
    ];
    for (id, command, is_error) in cases {
        for place in ["main", "lane"] {
            let env = Env::new();
            let mut put = vec![assistant(
                json!([{"type": "tool_use", "id": "p1", "name": "Bash", "input": {"command": command}}]),
                json!({}),
            )];
            if let Some(e) = is_error {
                put.push(user(
                    json!([{"type": "tool_result", "tool_use_id": "p1", "content": "error: no body", "is_error": e}]),
                    json!({}),
                ));
            }
            let mut rows = work_rows(&env.repo, 5);
            if place == "main" {
                rows.extend(put);
            } else {
                write_rows(
                    &env.project
                        .join(SID_A)
                        .join("subagents")
                        .join("agent-a1.jsonl"),
                    &put,
                    NOW - 3.0 * HOUR,
                );
            }
            env.transcript(SID_A, &rows, NOW - 2.0 * HOUR);
            let res = env.capture(&env.cfg(), NOW);
            assert_eq!(
                (n(&res, "covered"), n(&res, "carded")),
                (0, 1),
                "{id} {place}"
            );
        }
    }
}

#[test]
fn sm_put_with_a_result_that_is_not_an_error_covers() {
    for place in ["main", "lane"] {
        let env = Env::new();
        let put = vec![
            assistant(
                json!([{"type": "tool_use", "id": "p1", "name": "Bash", "input": {"command": "sm put --kind fact 'x'"}}]),
                json!({}),
            ),
            user(
                json!([{"type": "tool_result", "tool_use_id": "p1", "content": "stored m_X", "is_error": false}]),
                json!({}),
            ),
        ];
        let mut rows = work_rows(&env.repo, 5);
        if place == "main" {
            rows.extend(put);
        } else {
            write_rows(
                &env.project
                    .join(SID_A)
                    .join("subagents")
                    .join("agent-a1.jsonl"),
                &put,
                NOW - 3.0 * HOUR,
            );
        }
        env.transcript(SID_A, &rows, NOW - 2.0 * HOUR);
        let res = env.capture(&env.cfg(), NOW);
        assert_eq!((n(&res, "covered"), n(&res, "carded")), (1, 0), "{place}");
    }
}

#[test]
fn session_idle_under_idle_minutes_waits_for_a_later_run() {
    let env = Env::new();
    env.transcript(SID_A, &work_rows(&env.repo, 5), NOW - 59.0 * 60.0);
    let cfg = env.cfg();
    let first = env.capture(&cfg, NOW);
    assert_eq!((n(&first, "active"), n(&first, "carded")), (1, 0));
    let later = env.capture(&cfg, NOW + 2.0 * 60.0);
    assert_eq!((n(&later, "active"), n(&later, "carded")), (0, 1));
}

#[test]
fn transcript_older_than_since_days_is_not_counted() {
    let env = Env::new();
    env.transcript(SID_A, &work_rows(&env.repo, 5), NOW - 15.0 * 86400.0);
    let cfg = env.cfg();
    let res = env.capture(&cfg, NOW);
    assert_eq!(res.counts.values().sum::<i64>(), 0);
    let wider = capture_sessions_val(
        Some(env.home_str()),
        &cfg,
        false,
        Some(16.0),
        None,
        Some(NOW),
    )
    .unwrap();
    assert_eq!(n(&wider, "carded"), 1);
}

#[test]
fn unmapped_session_is_counted_not_carded() {
    let env = Env::new();
    let loose = env.tmp.join("loose");
    std::fs::create_dir_all(&loose).unwrap();
    env.transcript(SID_A, &work_rows(&loose, 5), NOW - 2.0 * HOUR);
    let res = env.capture(&env.cfg(), NOW);
    assert_eq!((n(&res, "unmapped"), n(&res, "carded")), (1, 0));
}

#[test]
fn second_run_writes_nothing_and_reads_no_transcript_bytes() {
    let env = Env::new();
    let carded = env.transcript(SID_A, &work_rows(&env.repo, 5), NOW - 2.0 * HOUR);
    let light = env.transcript(SID_B, &work_rows(&env.repo, 2), NOW - 2.0 * HOUR);
    let cfg = env.cfg();
    let first = env.capture(&cfg, NOW);
    assert_eq!((n(&first, "carded"), n(&first, "light")), (1, 1));
    let mode =
        |p: &Path, m: u32| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
    mode(&carded, 0);
    mode(&light, 0);
    let second = capture_sessions_val(Some(env.home_str()), &cfg, false, None, None, Some(NOW));
    mode(&carded, 0o644);
    mode(&light, 0o644);
    let second = second.unwrap();
    for (k, v) in &second.counts {
        assert_eq!(*v, if *k == "unchanged" { 2 } else { 0 }, "count {k}");
    }
    assert_eq!(env.calls().len(), 1);
    assert_eq!(cards(&env.home).len(), 1);
}

/// Not in the Python suite: a run of the Python `capture_sessions` (2026-11-05) on this setup gave
/// first `scanned=2 light=2`, second `scanned=1 unchanged=1 light=1`.
#[test]
fn a_transcript_with_a_new_mtime_and_the_same_size_is_scanned_again() {
    let env = Env::new();
    let touched = env.transcript(SID_B, &work_rows(&env.repo, 2), NOW - 2.0 * HOUR);
    env.transcript(SID_A, &work_rows(&env.repo, 2), NOW - 2.0 * HOUR);
    let cfg = env.cfg();
    let first = env.capture(&cfg, NOW);
    assert_eq!(
        (
            n(&first, "scanned"),
            n(&first, "unchanged"),
            n(&first, "light")
        ),
        (2, 0, 2)
    );
    set_mtime(&touched, NOW - 90.0 * 60.0);
    let second = env.capture(&cfg, NOW);
    assert_eq!(
        (
            n(&second, "scanned"),
            n(&second, "unchanged"),
            n(&second, "light")
        ),
        (1, 1, 1)
    );
}

#[test]
fn grown_transcript_of_a_carded_session_is_covered_not_carded_again() {
    let env = Env::new();
    let cfg = env.cfg();
    env.transcript(SID_A, &work_rows(&env.repo, 5), NOW - 2.0 * HOUR);
    env.capture(&cfg, NOW);
    env.transcript(SID_A, &work_rows(&env.repo, 7), NOW - 90.0 * 60.0);
    let res = env.capture(&cfg, NOW);
    assert_eq!(
        (n(&res, "scanned"), n(&res, "covered"), n(&res, "carded")),
        (1, 1, 0)
    );
}

// ---------------------------------------------------------------- cover ends at as_of (D2)

/// NOW + 1 h, after the time of `work_rows`.
const LATER: &str = "2027-01-15T09:00:00.000Z";

/// `rows` with each row's timestamp set to `ts`.
fn at(rows: Vec<Value>, ts: &str) -> Vec<Value> {
    rows.into_iter()
        .map(|mut r| {
            r["timestamp"] = json!(ts);
            r
        })
        .collect()
}

/// (status, last body line) of each session card.
fn card_rows(home: &Path) -> Vec<(String, String)> {
    let conn = common::open(home);
    let mut stmt = conn
        .prepare("SELECT status, body FROM items WHERE source LIKE 'session:%' ORDER BY rowid")
        .unwrap();
    stmt.query_map([], |r| {
        let body: String = r.get(1)?;
        Ok((r.get(0)?, body.lines().last().unwrap_or("").to_string()))
    })
    .unwrap()
    .collect::<rusqlite::Result<Vec<_>>>()
    .unwrap()
}

/// The stdin of each card call that holds `needle`.
fn stdins_with(env: &Env, needle: &str) -> Vec<String> {
    env.calls()
        .into_iter()
        .map(|c| c.stdin)
        .filter(|s| s.contains(needle))
        .collect()
}

#[test]
fn session_that_grows_past_its_card_gets_a_card_of_the_later_work_only() {
    let env = Env::new();
    let cfg = env.cfg();
    let write = |path: &str| {
        assistant(
            json!([{"type": "tool_use", "id": "w1", "name": "Write", "input": {"file_path": path}}]),
            json!({}),
        )
    };
    let mut rows = work_rows(&env.repo, 5);
    rows.push(write("/w/src/old.py"));
    env.transcript(SID_A, &rows, NOW - 2.0 * HOUR);
    assert_eq!(n(&env.capture(&cfg, NOW), "carded"), 1);
    rows.extend(work_rows_at(&env.repo, 5, LATER, "beta docs"));
    rows.extend(at(vec![write("/w/src/new.py")], LATER));
    env.transcript(SID_A, &rows, NOW + HOUR);
    let res = env.capture(&cfg, NOW + 3.0 * HOUR);
    assert_eq!(
        (n(&res, "scanned"), n(&res, "covered"), n(&res, "carded")),
        (1, 0, 1)
    );
    let later = stdins_with(&env, "beta docs");
    assert_eq!(later.len(), 1);
    assert!(later[0].starts_with("Owner: step 0 of the beta docs work"));
    assert!(!later[0].contains("alpha parser"), "{}", later[0]);
    let now_iso = epoch_to_as_of(NOW).unwrap();
    let later_iso = epoch_to_as_of(NOW + HOUR).unwrap();
    assert_eq!(
        card_rows(&env.home),
        [
            (
                "active".to_string(),
                format!(
                    "Session {SID_A}: owner prompts 5, commits 0, \
                     last active {now_iso}."
                )
            ),
            (
                "active".to_string(),
                format!(
                    "Session {SID_A}, work after {now_iso}: owner prompts 5, \
                     commits 0, last active {later_iso}."
                )
            ),
        ]
    );
    let refs: Vec<String> = cards(&env.home).into_iter().map(|c| c.refs).collect();
    let new: Vec<bool> = refs.iter().map(|r| r.contains("/w/src/new.py")).collect();
    let old: Vec<bool> = refs.iter().map(|r| r.contains("/w/src/old.py")).collect();
    assert_eq!(
        (new, old),
        (vec![false, true], vec![true, false]),
        "{refs:?}"
    );
}

/// A prompt and a commit after the card give a new card. With a commit before the card too,
/// the later card counts and names only the later commit (review U1 round 2: mutant
/// `later-commit`).
#[test]
fn a_commit_after_the_card_is_enough_for_a_new_card() {
    for early_commit in [false, true] {
        let env = Env::new();
        let cfg = env.cfg();
        let mut rows = work_rows(&env.repo, 5);
        if early_commit {
            rows.extend(commit_pair("c0", "[main 1111111] early fix", false));
        }
        env.transcript(SID_A, &rows, NOW - 2.0 * HOUR);
        assert_eq!(n(&env.capture(&cfg, NOW), "carded"), 1, "{early_commit}");
        rows.extend(work_rows_at(&env.repo, 1, LATER, "beta docs"));
        rows.extend(at(
            commit_pair("c1", "[main abc1234] fix parser", false),
            LATER,
        ));
        env.transcript(SID_A, &rows, NOW + HOUR);
        let res = env.capture(&cfg, NOW + 3.0 * HOUR);
        assert_eq!(
            (n(&res, "covered"), n(&res, "carded")),
            (0, 1),
            "{early_commit}"
        );
        let now_iso = epoch_to_as_of(NOW).unwrap();
        let later_iso = epoch_to_as_of(NOW + HOUR).unwrap();
        assert_eq!(
            card_rows(&env.home)[1].1,
            format!(
                "Session {SID_A}, work after {now_iso}: owner prompts 1, commits 1, \
                 last active {later_iso}."
            ),
            "{early_commit}"
        );
        // the card answer names abc1234 too, so both cards hold it; only the old one may hold
        // the early sha
        let later: String = common::open(&env.home)
            .query_row(
                "SELECT refs FROM items WHERE source LIKE 'session:%' ORDER BY rowid DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(later, "abc1234 src/alpha.py", "{early_commit}");
    }
}

/// Growth under the thresholds stays covered: 2 later prompts and no commit, or a commit with
/// no later owner prompt (the tasklog commit after a task log).
#[test]
fn small_growth_after_the_card_stays_covered() {
    let two = || work_rows_at(Path::new("/w"), 2, LATER, "beta docs");
    let commit = |id: &str| commit_pair(id, "[main abc1234] tasklog", false);
    // (case, a commit before the card, rows after it)
    for (id, base_commit, extra) in [
        ("two-prompts", false, two()),
        ("two-prompts-after-a-commit", true, two()),
        ("commit-only", false, at(commit("c2"), LATER)),
    ] {
        let env = Env::new();
        let cfg = env.cfg();
        let mut rows = work_rows(&env.repo, 5);
        if base_commit {
            rows.extend(commit("c1"));
        }
        env.transcript(SID_A, &rows, NOW - 2.0 * HOUR);
        assert_eq!(n(&env.capture(&cfg, NOW), "carded"), 1, "{id}");
        rows.extend(extra);
        env.transcript(SID_A, &rows, NOW + HOUR);
        let res = env.capture(&cfg, NOW + 3.0 * HOUR);
        assert_eq!(
            (n(&res, "scanned"), n(&res, "covered"), n(&res, "carded")),
            (1, 1, 0),
            "{id}"
        );
        assert_eq!(card_rows(&env.home).len(), 1, "{id}");
    }
}

/// A task item from before the work no longer covers it. A date-only as_of is midnight of that
/// day like any other value (lead decision 2026-11-06, review U1 row 3: sm stores every as_of
/// with a time), and only an unparsed as_of covers the whole transcript.
#[test]
fn an_item_covers_a_session_only_up_to_its_as_of() {
    let task = format!("task:20270115-080000-{}-alpha-fix-1a2b", &SID_A[..8]);
    let handoff = format!("handoff:20270115-080000-{SID_A}.md");
    let before_hour = epoch_to_as_of(NOW - HOUR).unwrap();
    let before_sec = epoch_to_as_of(NOW - 1.0).unwrap();
    let at_now = epoch_to_as_of(NOW).unwrap();
    let cases = [
        ("task-before", task.as_str(), before_hour.as_str(), (0, 1)),
        (
            "handoff-before",
            handoff.as_str(),
            before_sec.as_str(),
            (0, 1),
        ),
        ("task-at", task.as_str(), at_now.as_str(), (1, 0)),
        ("date-only-before", task.as_str(), "2027-01-14", (0, 1)),
        ("date-only-after", task.as_str(), "2027-01-16", (1, 0)),
        ("unparsed", task.as_str(), "last week", (1, 0)),
    ];
    for (id, source, as_of, want) in cases {
        let env = Env::new();
        // a put checks as_of, so the case's value goes in after it
        store(&env.home, source, "");
        common::open(&env.home)
            .execute("UPDATE items SET as_of = ?", [as_of])
            .unwrap();
        env.transcript(SID_A, &work_rows(&env.repo, 5), NOW - 2.0 * HOUR);
        let res = env.capture(&env.cfg(), NOW);
        assert_eq!((n(&res, "covered"), n(&res, "carded")), want, "{id}");
    }
}

/// The newest cover time wins, across items of one kind and across sid8 and full-id items.
#[test]
fn the_newest_cover_time_of_several_items_wins() {
    let env = Env::new();
    let item = |id: &str, source: &str, evidence: &str, as_of: &str| {
        Item {
            source: source.into(),
            evidence: evidence.into(),
            as_of: as_of.into(),
            ..Item::bare(id, "alpha", "task", "t", id, "derived")
        }
        .post_init()
    };
    let sid8 = &SID_A[..8];
    let at_now = epoch_to_as_of(NOW).unwrap();
    let before_hour = epoch_to_as_of(NOW - HOUR).unwrap();
    let items = [
        item(
            "m_A",
            &format!("task:20270115-080000-{sid8}-a-1a2b"),
            "",
            &at_now,
        ),
        item(
            "m_B",
            &format!("task:20270115-070000-{sid8}-b-1a2b"),
            "",
            &before_hour,
        ),
        item("m_C", "", &format!("transcript {SID_A}"), &before_hour),
    ];
    let res = put_items_batch(&common::open(&env.home), &items, false).unwrap();
    assert!(res.5.is_empty(), "store failed: {:?}", res.5);
    env.transcript(SID_A, &work_rows(&env.repo, 5), NOW - 2.0 * HOUR);
    let res = env.capture(&env.cfg(), NOW);
    assert_eq!((n(&res, "covered"), n(&res, "carded")), (1, 0));
}

/// A put covers up to the time of its tool_use row, in the main transcript or a lane.
#[test]
fn a_put_covers_the_session_up_to_its_own_time() {
    for place in ["main", "lane"] {
        let env = Env::new();
        let put = at(
            vec![assistant(
                json!([{"type": "tool_use", "id": "p1", "name": "Bash", "input": {"command": "sm put --kind fact 'x'"}}]),
                json!({}),
            )],
            "2027-01-15T08:00:00.000Z",
        );
        let mut rows = work_rows(&env.repo, 5);
        if place == "main" {
            rows.extend(put);
        } else {
            write_rows(
                &env.project
                    .join(SID_A)
                    .join("subagents")
                    .join("agent-a1.jsonl"),
                &put,
                NOW - 3.0 * HOUR,
            );
        }
        rows.extend(work_rows_at(&env.repo, 5, LATER, "beta docs"));
        env.transcript(SID_A, &rows, NOW + HOUR);
        let res = env.capture(&env.cfg(), NOW + 3.0 * HOUR);
        assert_eq!((n(&res, "covered"), n(&res, "carded")), (0, 1), "{place}");
        let later = stdins_with(&env, "beta docs");
        assert_eq!(later.len(), 1, "{place}");
        assert!(!later[0].contains("alpha parser"), "{place}: {}", later[0]);
    }
}

#[test]
fn max_per_run_caps_cards_and_the_next_run_takes_the_rest() {
    let env = Env::new();
    for (k, sid) in [SID_A, SID_B, SID_C].iter().enumerate() {
        env.transcript(sid, &work_rows(&env.repo, 5), NOW - (2.0 + k as f64) * HOUR);
    }
    let cfg = env.cfg_with("max_per_run = 2\n", "");
    let res1 = env.capture(&cfg, NOW);
    let res2 = env.capture(&cfg, NOW);
    assert_eq!((n(&res1, "carded"), n(&res2, "carded")), (2, 1));
    assert_eq!(
        sources(&env.home),
        [SID_A, SID_B, SID_C].map(|s| format!("session:{s}"))
    );
}

#[test]
fn catch_up_part_runs_claude_from_config_and_honors_max_per_run() {
    let env = Env::new();
    let log = env.tmp.join("claude-calls.log");
    let own = env.tmp.join("claude");
    common::write(
        &own,
        &format!(
            "#!/bin/sh\necho \"$1 $2 $3\" >> {}\ncat > /dev/null\nprintf \"%s\" \"{CARD_ANSWER}\"\n",
            log.display()
        ),
    );
    std::fs::set_permissions(&own, std::fs::Permissions::from_mode(0o755)).unwrap();
    env.write_config("max_per_run = 1\n", "", Some(&own));
    let now = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    for (k, sid) in [SID_A, SID_B].iter().enumerate() {
        env.transcript(sid, &work_rows(&env.repo, 5), now - (2.0 + k as f64) * HOUR);
    }
    let cfg = simple_memory::config::load_config_value(Some(env.home_str())).unwrap();
    let counts = run(&env.home, &cfg, false).unwrap();
    assert_eq!(
        (counts["candidates"], counts["carded"], counts["plain"]),
        (1, 1, 0)
    );
    assert_eq!(
        std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["-p --model haiku"]
    );
    assert_eq!(
        cards(&env.home)
            .iter()
            .map(|c| c.title.as_str())
            .collect::<Vec<_>>(),
        ["Alpha parser fixed and pushed"]
    );
}

#[test]
fn dry_run_counts_by_repo_and_writes_nothing() {
    let env = Env::new();
    for (k, sid) in [SID_A, SID_B, SID_C].iter().enumerate() {
        env.transcript(sid, &work_rows(&env.repo, 5), NOW - (2.0 + k as f64) * HOUR);
    }
    let cfg = env.cfg_with("max_per_run = 1\n", "");
    let res =
        capture_sessions_val(Some(env.home_str()), &cfg, true, None, None, Some(NOW)).unwrap();
    assert_eq!((n(&res, "candidates"), n(&res, "carded")), (3, 0));
    assert_eq!(
        res.by_repo
            .iter()
            .map(|(k, v)| (k.as_str(), *v))
            .collect::<Vec<_>>(),
        [("alpha", 3)]
    );
    assert!(env.calls().is_empty());
    assert!(cards(&env.home).is_empty());
    assert!(!env.home.join("capture-state.json").exists());
}

#[test]
fn missing_transcript_root_raises() {
    let env = Env::new();
    env.cfg();
    let text = std::fs::read_to_string(env.home.join("config.toml")).unwrap();
    let text = text.replace(
        env.root.to_str().unwrap(),
        env.tmp.join("nowhere").to_str().unwrap(),
    );
    common::write(&env.home.join("config.toml"), &text);
    let cfg = load_config_value(Some(env.home_str())).unwrap();
    let err =
        capture_sessions_val(Some(env.home_str()), &cfg, false, None, None, Some(NOW)).unwrap_err();
    assert_eq!(err.class, "FileNotFoundError");
    assert!(err.msg.contains("nowhere"), "{}", err.msg);
}

#[test]
fn cli_import_sessions_dry_run_prints_counts() {
    let env = Env::new();
    env.write_config("", "", None);
    let now = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    env.transcript(SID_A, &work_rows(&env.repo, 5), now - 2.0 * HOUR);
    let (code, out, _) = common::sm(
        &env.home,
        &["import", "sessions", "--dry-run", "--since-days", "1"],
    );
    assert_eq!(code, 0);
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        [
            "import sessions (dry-run): scanned=1 unchanged=0 active=0 headless=0 light=0 covered=0 \
             unmapped=0 candidates=1 carded=0 plain=0 unreadable=0",
            "  repo alpha: 1",
        ]
    );
}

#[test]
fn cli_import_sessions_reports_a_missing_root() {
    let env = Env::new();
    common::write(
        &env.home.join("config.toml"),
        &format!(
            "[capture]\nroot = \"{}\"\n",
            env.tmp.join("nowhere").display()
        ),
    );
    let (code, _, err) = common::sm(&env.home, &["import", "sessions", "--dry-run"]);
    assert_eq!(code, 1);
    assert!(err.contains("is not a directory"), "{err}");
}

#[test]
fn card_without_timestamps_takes_as_of_from_the_file_time() {
    let env = Env::new();
    let rows: Vec<Value> = (0..5)
        .map(|k| {
            ask(
                &format!("ask {k}"),
                json!({"cwd": env.repo.to_str().unwrap(), "turnOrigin": "human"}),
            )
        })
        .collect();
    env.transcript(SID_A, &rows, NOW - 2.0 * HOUR);
    env.capture(&env.cfg(), NOW);
    let expected = epoch_to_as_of(NOW - 2.0 * HOUR).unwrap();
    assert_eq!(
        cards(&env.home)
            .iter()
            .map(|c| c.as_of.as_str())
            .collect::<Vec<_>>(),
        [expected.as_str()]
    );
}

#[test]
fn repo_falls_back_to_the_project_folder_name() {
    let env = Env::new();
    let code = env.tmp.join("code");
    std::fs::create_dir_all(code.join("beta")).unwrap();
    let cfg = env.cfg_with(
        "",
        &format!(
            "[repos]\nroots = [\"{}\"]\n[repo_aliases]\nbeta = \"beta-main\"\n",
            code.display()
        ),
    );
    let rows: Vec<Value> = (0..5)
        .map(|k| ask(&format!("ask {k}"), json!({"turnOrigin": "human"})))
        .collect();
    let key: String = code
        .join("beta")
        .to_str()
        .unwrap()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    write_rows(
        &env.root.join(&key).join(format!("{SID_A}.jsonl")),
        &rows,
        NOW - 2.0 * HOUR,
    );
    // a folder name under no root maps to no repo: the session is counted unmapped
    write_rows(
        &env.root
            .join("-u-x-elsewhere-gamma")
            .join(format!("{SID_B}.jsonl")),
        &rows,
        NOW - 2.0 * HOUR,
    );
    let res = env.capture(&cfg, NOW);
    assert_eq!(
        res.by_repo
            .iter()
            .map(|(k, v)| (k.as_str(), *v))
            .collect::<Vec<_>>(),
        [("beta-main", 1)]
    );
    assert_eq!(n(&res, "unmapped"), 1);
}

#[test]
fn a_card_the_store_refuses_raises_and_keeps_the_session_open() {
    let env = Env::new();
    let conn = common::open(&env.home);
    conn.execute_batch(
        "CREATE TRIGGER refuse_cards BEFORE INSERT ON items WHEN NEW.source LIKE 'session:%' \
         BEGIN SELECT RAISE(ABORT, 'cards refused'); END",
    )
    .unwrap();
    drop(conn);
    env.transcript(SID_A, &work_rows(&env.repo, 5), NOW - 2.0 * HOUR);
    let err = capture_sessions_val(
        Some(env.home_str()),
        &env.cfg(),
        false,
        None,
        None,
        Some(NOW),
    )
    .unwrap_err();
    assert_eq!(err.class, "RuntimeError");
    assert!(err.msg.contains("cards refused"), "{}", err.msg);
    let state: Value = serde_json::from_str(
        &std::fs::read_to_string(env.home.join("capture-state.json")).unwrap(),
    )
    .unwrap();
    assert!(state.get(SID_A).is_none(), "{state}");
}

#[test]
fn state_file_that_is_not_an_object_raises() {
    let env = Env::new();
    common::write(&env.home.join("capture-state.json"), "[]");
    let err = capture_sessions_val(
        Some(env.home_str()),
        &env.cfg(),
        false,
        None,
        None,
        Some(NOW),
    )
    .unwrap_err();
    assert_eq!(err.class, "TypeError");
    assert!(err.msg.contains("expected an object"), "{}", err.msg);
}

// ---------------------------------------------------------------- agy conversations

const AGY_A: &str = "a9a9a9a9-1111-4111-8111-00000000000a";
const AGY_B: &str = "b9b9b9b9-2222-4222-8222-00000000000b";
const AGY_TS: &str = "2027-01-15T08:00:00Z";

/// A step row of an agy log: text plus tool calls, each `(name, key, value)` with the value
/// JSON-encoded as agy 1.5.16 writes most args.
fn agy_step(text: &str, calls: &[(&str, &str, &str)]) -> Value {
    let calls: Vec<Value> = calls
        .iter()
        .map(|(name, key, value)| {
            json!({"name": name, "args": {*key: serde_json::to_string(value).unwrap()}})
        })
        .collect();
    let mut row = json!({"step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE",
        "status": "DONE", "created_at": AGY_TS, "model": "m"});
    if !text.is_empty() {
        row["content"] = json!(text);
    }
    if !calls.is_empty() {
        row["tool_calls"] = json!(calls);
    }
    row
}

/// `prompts` owner prompts "step N of the <work> work", each with agy's metadata block and a
/// reply step that reads each of `paths`, plus the rows that are not prompts.
fn agy_rows(prompts: usize, work: &str, paths: &[&str]) -> Vec<Value> {
    let mut rows = vec![
        json!({"step_index": 0, "source": "SYSTEM_SDK", "type": "USER_INPUT",
        "status": "DONE", "created_at": AGY_TS, "content": "<USER_REQUEST>\nsdk note\n</USER_REQUEST>"}),
    ];
    for n in 0..prompts {
        rows.push(json!({"step_index": 2, "source": "USER_EXPLICIT", "type": "USER_INPUT",
            "status": "DONE", "created_at": AGY_TS,
            "content": format!("<USER_REQUEST>\nstep {n} of the {work} work\n</USER_REQUEST>\n\
                <ADDITIONAL_METADATA>\nThe current local time is: 2027-01-15T15:00:00+07:00.\n</ADDITIONAL_METADATA>")}));
        rows.push(
            json!({"step_index": 3, "source": "SYSTEM_SDK", "type": "EPHEMERAL_MESSAGE",
            "status": "DONE", "created_at": AGY_TS, "content": "clock"}),
        );
        let calls: Vec<(&str, &str, &str)> =
            paths.iter().map(|p| ("read_file", "Path", *p)).collect();
        rows.push(agy_step(&format!("Done with step {n}."), &calls));
    }
    rows
}

impl Env {
    fn agy_root(&self) -> PathBuf {
        self.tmp.join("brain")
    }

    /// The log of conversation `id` under the agy root, written with `mtime`.
    fn agy(&self, id: &str, rows: &[Value], mtime: f64) -> PathBuf {
        let log = self
            .agy_root()
            .join(id)
            .join(".system_generated/logs/transcript.jsonl");
        write_rows(&log, rows, mtime)
    }

    /// `[capture] agy_root` set, `[repos] roots` = `<tmp>/code` holding beta and gamma, and
    /// beta aliased to beta-main.
    fn agy_config(&self) -> PathBuf {
        let code = self.tmp.join("code");
        for name in ["beta", "gamma"] {
            std::fs::create_dir_all(code.join(name)).unwrap();
        }
        self.write_config(
            &format!("agy_root = \"{}\"", self.agy_root().display()),
            &format!(
                "[repos]\nroots = [\"{}\"]\n[repo_aliases]\nbeta = \"beta-main\"\n",
                code.display()
            ),
            Some(&self.stub.join("claude")),
        );
        code
    }

    /// `sm <args>` with the clock offset fixed, as a user runs it.
    fn sm(&self, args: &[&str]) -> (i32, String, String) {
        common::sm_env(&self.home, args, &[("SM_UTC_OFFSET", "+00:00")])
    }
}

fn now_epoch() -> f64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

#[test]
fn agy_conversation_gets_one_card_with_the_repo_its_paths_name_most() {
    let env = Env::new();
    let code = env.agy_config();
    let beta = code.join("beta/src/a.py");
    let gamma = code.join("gamma/x.py");
    let (beta, gamma) = (beta.to_str().unwrap(), gamma.to_str().unwrap());
    // beta: 5 reads + 1 write = 6 (aliased to beta-main); gamma: 5 reads + 2 views = 7, wins
    let mut rows = agy_rows(5, "beta", &[beta, gamma, "/etc/hosts"]);
    // a commit line in the output of a step that ran no commit is not a commit
    rows.push(
        json!({"step_index": 8, "source": "MODEL", "type": "GENERIC", "status": "DONE",
        "created_at": AGY_TS, "content": "Showing lines 1-1\n[main 9999999] an old subject"}),
    );
    rows.push(agy_step(
        "",
        &[
            ("view_file", "AbsolutePath", &format!("file://{gamma}")),
            ("view_file", "AbsolutePath", gamma),
            (
                "run_command",
                "CommandLine",
                "git commit -m 'fix beta loader'",
            ),
        ],
    ));
    rows.push(
        json!({"step_index": 9, "source": "MODEL", "type": "GENERIC", "status": "DONE",
        "created_at": AGY_TS, "content": "Command exited with code 0.\n\nCommand output:\n\
         [main abc1234] fix beta loader\r\n 1 file changed\r\n"}),
    );
    rows.push(agy_step("", &[("write_file", "Path", beta)]));
    let log = env.agy(AGY_A, &rows, now_epoch() - 2.0 * HOUR);
    let (code_rc, out, err) = env.sm(&["import", "sessions"]);
    assert_eq!(code_rc, 0, "{err}");
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        [
            "import sessions (applied): scanned=1 unchanged=0 active=0 headless=0 light=0 covered=0 \
             unmapped=0 candidates=1 carded=1 plain=0 unreadable=0",
            "  repo gamma: 1",
        ]
    );
    let got = cards(&env.home);
    assert_eq!(got.len(), 1);
    let card = &got[0];
    assert_eq!(card.repo, "gamma");
    assert_eq!(card.source, format!("session:{AGY_A}"));
    assert_eq!(card.evidence, log.to_str().unwrap());
    assert_eq!(card.tags, "session-card");
    assert_eq!(card.title, "Alpha parser fixed and pushed");
    assert_eq!(card.as_of, "2027-01-15T08:00:00+00:00");
    assert!(
        card.body.ends_with(&format!(
            "\n\nSession {AGY_A}: owner prompts 5, commits 1, last active 2027-01-15T08:00:00+00:00."
        )),
        "{}",
        card.body
    );
    let refs: Vec<&str> = card.refs.split_whitespace().collect();
    assert_eq!(refs[..2], ["abc1234", beta]);
    let calls = env.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].hook, "0");
    assert!(
        calls[0].stdin.starts_with(
            "Owner: step 0 of the beta work\n\nAgent: Done with step 0.\n\nOwner: step 1"
        ),
        "{}",
        calls[0].stdin
    );
}

#[test]
fn repo_alias_names_the_repo_of_an_agy_conversation() {
    let env = Env::new();
    let code = env.agy_config();
    let (beta, gamma) = (code.join("beta/a.py"), code.join("gamma/b.py"));
    let (beta, gamma) = (beta.to_str().unwrap(), gamma.to_str().unwrap());
    // beta twice per step, gamma once: beta-main
    env.agy(
        AGY_A,
        &agy_rows(5, "beta", &[gamma, beta, beta]),
        now_epoch() - 2.0 * HOUR,
    );
    let (_, out, err) = env.sm(&["import", "sessions", "--dry-run"]);
    assert_eq!(
        out.lines().nth(1),
        Some("  repo beta-main: 1"),
        "{out}{err}"
    );
}

#[test]
fn dispatched_agy_run_gets_no_card() {
    let env = Env::new();
    let code = env.agy_config();
    let beta = code.join("beta/a.py");
    let rows = agy_rows(6, "beta", &[beta.to_str().unwrap()]);
    let t = now_epoch() - 2.0 * HOUR;
    env.agy(AGY_A, &rows, t);
    env.agy(AGY_B, &rows, t);
    let task = env.tmp.join("dispatch/run-1");
    common::write(&task.join("session.id"), &format!("{AGY_B}\n"));
    let gone = env.tmp.join("dispatch/run-gone");
    common::write(
        &env.tmp.join(".gemini/agy-ledger.jsonl"),
        &format!(
            "{}\nnot json\n{}\n{{\"label\": \"no task dir\"}}\n",
            json!({"task_dir": task, "status": "SUCCESS"}),
            json!({"task_dir": gone, "status": "ERROR"})
        ),
    );
    let (rc, out, err) = env.sm(&["import", "sessions"]);
    assert_eq!(rc, 0, "{err}");
    assert_eq!(
        out.lines().next(),
        Some(
            "import sessions (applied): scanned=1 unchanged=0 active=0 headless=1 light=0 covered=0 \
             unmapped=0 candidates=1 carded=1 plain=0 unreadable=0"
        )
    );
    assert_eq!(sources(&env.home), [format!("session:{AGY_A}")]);
    // the second run reads neither again
    let (_, out, _) = env.sm(&["import", "sessions"]);
    assert!(
        out.starts_with("import sessions (applied): scanned=0 unchanged=2 "),
        "{out}"
    );
}

#[test]
fn agy_needs_min_prompts_and_idle_time_and_maps_no_path_to_unassigned() {
    let env = Env::new();
    env.agy_config();
    let t = now_epoch() - 2.0 * HOUR;
    // 4 prompts and a commit: light (a commit does not stand in for prompts)
    let mut few = agy_rows(4, "few", &[]);
    few.push(agy_step(
        "",
        &[("run_command", "CommandLine", "git commit -m x")],
    ));
    few.push(json!({"type": "GENERIC", "created_at": AGY_TS, "content": "[main def5678] x"}));
    env.agy(AGY_A, &few, t);
    // 5 prompts naming no repo path: a card in unassigned
    env.agy(AGY_B, &agy_rows(5, "home", &["/etc/hosts"]), t);
    // still in use
    env.agy(SID_C, &agy_rows(9, "busy", &[]), now_epoch() - 600.0);
    let (_, out, err) = env.sm(&["import", "sessions", "--dry-run"]);
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        [
            "import sessions (dry-run): scanned=2 unchanged=0 active=1 headless=0 light=1 \
             covered=0 unmapped=0 candidates=1 carded=0 plain=0 unreadable=0",
            "  repo unassigned: 1",
        ],
        "{err}"
    );
}

#[test]
fn empty_agy_root_turns_the_source_off_and_a_missing_one_reads_nothing() {
    let env = Env::new();
    env.agy(AGY_A, &agy_rows(5, "x", &[]), now_epoch() - 2.0 * HOUR);
    let off = "import sessions (dry-run): scanned=0 unchanged=0 active=0 headless=0 light=0 \
               covered=0 unmapped=0 candidates=0 carded=0 plain=0 unreadable=0";
    env.write_config("agy_root = \"\"", "", None);
    let (rc, out, err) = env.sm(&["import", "sessions", "--dry-run"]);
    assert_eq!((rc, out.trim_end()), (0, off), "{err}");
    let missing = env.tmp.join("no-brain");
    env.write_config(&format!("agy_root = \"{}\"", missing.display()), "", None);
    let (rc, out, err) = env.sm(&["import", "sessions", "--dry-run"]);
    assert_eq!((rc, out.trim_end()), (0, off), "{err}");
}

#[test]
fn agy_conversation_that_ran_sm_put_or_is_named_by_an_item_is_covered() {
    let env = Env::new();
    env.agy_config();
    let t = now_epoch() - 2.0 * HOUR;
    let mut put = agy_rows(5, "put", &[]);
    put.push(agy_step(
        "",
        &[("run_command", "CommandLine", "sm put 'done' --tag executed")],
    ));
    env.agy(AGY_A, &put, t);
    env.agy(AGY_B, &agy_rows(5, "named", &[]), t);
    store_at(&env.home, "task:x", &format!("brain/{AGY_B}"), "2099-01-01");
    let (_, out, err) = env.sm(&["import", "sessions", "--dry-run"]);
    assert!(
        out.starts_with(
            "import sessions (dry-run): scanned=2 unchanged=0 active=0 headless=0 light=0 \
             covered=2 unmapped=0 candidates=0"
        ),
        "{out}{err}"
    );
}

#[test]
fn agy_work_after_an_item_needs_min_prompts_of_its_own() {
    let env = Env::new();
    env.agy_config();
    let t = now_epoch() - 2.0 * HOUR;
    let at = |rows: Vec<Value>, ts: &str| -> Vec<Value> {
        rows.into_iter()
            .map(|mut r| {
                r["created_at"] = json!(ts);
                r
            })
            .collect()
    };
    // A: 5 prompts, an item up to 09:00, 5 more prompts at 10:00: a card of the later part
    let mut a = at(agy_rows(5, "early", &[]), "2027-01-15T08:00:00Z");
    a.extend(at(agy_rows(5, "late", &[]), "2027-01-15T10:00:00Z"));
    env.agy(AGY_A, &a, t);
    // B: an item up to 09:00, then 1 prompt and a commit: covered
    let mut b = at(agy_rows(5, "early", &[]), "2027-01-15T08:00:00Z");
    let mut late = agy_rows(1, "late", &[]);
    late.push(agy_step(
        "",
        &[("run_command", "CommandLine", "git commit -m y")],
    ));
    late.push(json!({"type": "GENERIC", "content": "[main aaa1111] y"}));
    b.extend(at(late, "2027-01-15T10:00:00Z"));
    env.agy(AGY_B, &b, t);
    // one item names both (two equal items would dedupe into one)
    let evidence = format!("brain/{AGY_A} brain/{AGY_B}");
    store_at(&env.home, "task:ab", &evidence, "2027-01-15T09:00:00+00:00");
    let (rc, out, err) = env.sm(&["import", "sessions"]);
    assert_eq!(rc, 0, "{err}");
    assert!(
        out.contains(" covered=1 unmapped=0 candidates=1 carded=1 "),
        "{out}"
    );
    let got = cards(&env.home);
    assert_eq!(got.len(), 1);
    assert!(
        got[0].body.ends_with(&format!(
            "Session {AGY_A}, work after 2027-01-15T09:00:00+00:00: owner prompts 5, commits 0, \
             last active 2027-01-15T10:00:00+00:00."
        )),
        "{}",
        got[0].body
    );
    assert!(
        env.calls()[0]
            .stdin
            .starts_with("Owner: step 0 of the late work")
    );
}

#[test]
fn agy_commit_in_a_cut_command_counts_from_the_full_output_file_in_its_steps_folder() {
    let env = Env::new();
    env.agy_config();
    let generated = env.agy_root().join(AGY_A).join(".system_generated");
    let output = generated.join("steps/9/output.txt");
    common::write(&output, "Total 3\r\n[main abc1234] cut commit\r\n");
    // a file outside the steps folder, or reached through "..", is not read
    let outside = env.tmp.join("elsewhere/output.txt");
    common::write(&outside, "[main fed4321] outside\n");
    let dotdot = generated.join("evil.txt");
    common::write(&dotdot, "[main 0dd0dd0] dotdot\n");
    let note = |file: &str| {
        format!(
            "Created At: {AGY_TS}\nThe tool's output was truncated due to being too long. You can \
             find the full output in a file at file://{file}.\n\nHere is a preview:\nTotal 3"
        )
    };
    let mut rows = agy_rows(5, "cut", &[]);
    // agy keeps the head of a long argument, still JSON-escaped, and a marker
    let cut = format!("{}\n<truncated 1928 bytes>", r#""set -e\necho one"#);
    rows.push(
        json!({"step_index": 8, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
        "created_at": AGY_TS, "tool_calls": [{"name": "run_command", "args": {"CommandLine": cut}}]}),
    );
    let steps = generated.join("steps");
    for file in [
        output.display().to_string(),
        outside.display().to_string(),
        format!("{}/../evil.txt", steps.display()),
    ] {
        rows.push(
            json!({"step_index": 9, "source": "MODEL", "type": "GENERIC", "status": "DONE",
            "created_at": AGY_TS, "content": note(&file)}),
        );
    }
    env.agy(AGY_A, &rows, now_epoch() - 2.0 * HOUR);
    let (code_rc, _, err) = env.sm(&["import", "sessions"]);
    assert_eq!(code_rc, 0, "{err}");
    let got = cards(&env.home);
    assert_eq!(got.len(), 1);
    let card = &got[0];
    assert!(
        card.body.ends_with(&format!(
            "\n\nSession {AGY_A}: owner prompts 5, commits 1, last active 2027-01-15T08:00:00+00:00."
        )),
        "{}",
        card.body
    );
    let refs: Vec<&str> = card.refs.split_whitespace().collect();
    assert_eq!(refs[0], "abc1234");
    assert!(
        !card.refs.contains("fed4321") && !card.refs.contains("0dd0dd0"),
        "{}",
        card.refs
    );
}

#[test]
fn agy_full_output_through_a_symlink_or_past_the_size_cap_is_not_read() {
    let env = Env::new();
    env.agy_config();
    let generated = env.agy_root().join(AGY_A).join(".system_generated");
    // steps/9 links to a folder outside the conversation
    let outside = env.tmp.join("secret");
    common::write(&outside.join("out.txt"), "[main 5ec5ec5] outside subject\n");
    std::fs::create_dir_all(generated.join("steps")).unwrap();
    std::os::unix::fs::symlink(&outside, generated.join("steps/9")).unwrap();
    // steps/10 holds a commit line only past the first 16 MiB
    let big = generated.join("steps/10/output.txt");
    let mut text = "x".repeat(16 * 1024 * 1024);
    text.push_str("\n[main b16b16b] past the cap\n");
    common::write(&big, &text);
    let note = |file: String| {
        json!({"step_index": 9, "source": "MODEL", "type": "GENERIC", "status": "DONE",
        "created_at": AGY_TS, "content": format!("The tool's output was truncated due to being \
        too long. You can find the full output in a file at file://{file}.\n\nHere is a preview:\nx")})
    };
    let mut rows = agy_rows(5, "link", &[]);
    rows.push(agy_step(
        "",
        &[("run_command", "CommandLine", "git commit -m a")],
    ));
    rows.push(note(format!("{}/steps/9/out.txt", generated.display())));
    rows.push(note(big.display().to_string()));
    env.agy(AGY_A, &rows, now_epoch() - 2.0 * HOUR);
    let (rc, _, err) = env.sm(&["import", "sessions"]);
    assert_eq!(rc, 0, "{err}");
    let got = cards(&env.home);
    assert_eq!(got.len(), 1);
    assert!(
        got[0].body.contains("owner prompts 5, commits 0,"),
        "{}",
        got[0].body
    );
    assert!(
        !got[0].refs.contains("5ec5ec5") && !got[0].refs.contains("b16b16b"),
        "{}",
        got[0].refs
    );
}

#[test]
fn a_file_that_is_not_utf8_is_counted_unreadable_and_the_run_goes_on() {
    let env = Env::new();
    let code = env.agy_config();
    let t = now_epoch() - 2.0 * HOUR;
    // agy was writing a row when the log was read: it ends inside "ử"
    let beta = code.join("beta/a.py");
    let log = env.agy(AGY_A, &agy_rows(5, "beta", &[beta.to_str().unwrap()]), t);
    let mut bytes = std::fs::read(&log).unwrap();
    bytes.extend_from_slice(b"{\"type\":\"USER_INPUT\",\"content\":\"s\xe1\xbb");
    std::fs::write(&log, bytes).unwrap();
    set_mtime(&log, t);
    // a whole agy conversation, and a ledger with a row and a session.id that are not UTF-8
    env.agy(AGY_B, &agy_rows(5, "beta", &[beta.to_str().unwrap()]), t);
    let task = env.tmp.join("dispatch/run-1");
    std::fs::create_dir_all(&task).unwrap();
    std::fs::write(task.join("session.id"), b"\xff\xfe\n").unwrap();
    let ledger = env.tmp.join(".gemini/agy-ledger.jsonl");
    let mut rows = b"{\"task_dir\": \"\xff\"}\n".to_vec();
    rows.extend_from_slice(format!("{}\n", json!({"task_dir": task})).as_bytes());
    common::write(&ledger, "");
    std::fs::write(&ledger, rows).unwrap();
    // a Claude Code transcript that is not UTF-8 either
    let bad = env.transcript(SID_A, &work_rows(&env.repo, 5), t);
    let mut bytes = std::fs::read(&bad).unwrap();
    bytes.extend_from_slice(b"{\"type\":\"user\",\"x\":\"\xff\"}\n");
    std::fs::write(&bad, bytes).unwrap();
    set_mtime(&bad, t);
    let (rc, out, err) = env.sm(&["import", "sessions"]);
    assert_eq!(rc, 0, "{err}");
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        [
            "import sessions (applied): scanned=3 unchanged=0 active=0 headless=0 light=0 covered=0 \
             unmapped=0 candidates=1 carded=1 plain=0 unreadable=2",
            "  repo beta-main: 1",
        ]
    );
    assert_eq!(sources(&env.home), [format!("session:{AGY_B}")]);
    // the state remembers the unreadable files until they change
    let (_, out, _) = env.sm(&["import", "sessions"]);
    assert!(
        out.starts_with("import sessions (applied): scanned=0 unchanged=3 "),
        "{out}"
    );
}

// ---------------------------------------------------------------- OMP sessions

const OMP_SID: &str = "01aaaaaa-4444-7444-8444-00000000000d";
const OMP_TS: &str = "2027-01-15T08:00:00.000Z";

/// An OMP session row of `role` with `content`.
fn omp_msg(role: &str, content: Value) -> Value {
    json!({"type": "message", "timestamp": OMP_TS, "message": {"role": role, "content": content}})
}

/// An OMP session in `cwd`: `prompts` owner prompts, each answered, then one commit.
fn omp_rows(cwd: &str, prompts: usize) -> Vec<Value> {
    let mut rows = vec![
        json!({"type": "title", "v": 1, "title": "x"}),
        json!({"type": "session", "version": 3, "id": OMP_SID, "timestamp": OMP_TS, "cwd": cwd}),
    ];
    for n in 0..prompts {
        rows.push(omp_msg(
            "user",
            json!([{"type": "text", "text": format!("step {n} of the beta work")}]),
        ));
        rows.push(omp_msg(
            "assistant",
            json!([{"type": "text", "text": format!("Done with step {n}.")}]),
        ));
    }
    rows.push(omp_msg(
        "assistant",
        json!([{"type": "toolCall", "id": "t1", "name": "bash",
            "arguments": {"command": "git commit -m 'fix beta loader'"}}]),
    ));
    rows.push(
        json!({"type": "message", "timestamp": OMP_TS, "message": {"role": "toolResult",
        "toolCallId": "t1", "toolName": "bash", "isError": false,
        "content": [{"type": "text", "text": "[main abc1234] fix beta loader\n 1 file changed"}]}}),
    );
    rows
}

impl Env {
    fn omp_root(&self) -> PathBuf {
        self.tmp.join("omp-sessions")
    }

    /// `[capture] omp_root` set; the stub answers for Haiku.
    fn omp_config(&self) {
        self.write_config(
            &format!("omp_root = \"{}\"", self.omp_root().display()),
            "",
            Some(&self.stub.join("claude")),
        );
    }
}

#[test]
fn omp_session_gets_one_card_with_the_repo_of_its_cwd() {
    let env = Env::new();
    env.omp_config();
    // the cwd is a git repo, as for a Claude Code session
    let cwd = env.repo.clone();
    let log = write_rows(
        &env.omp_root()
            .join("-code-beta")
            .join(format!("2027-01-15T07-00-00-000Z_{OMP_SID}.jsonl")),
        &omp_rows(cwd.to_str().unwrap(), 5),
        now_epoch() - 2.0 * HOUR,
    );
    let (rc, out, err) = env.sm(&["import", "sessions"]);
    assert_eq!(rc, 0, "{err}");
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        [
            "import sessions (applied): scanned=1 unchanged=0 active=0 headless=0 light=0 covered=0 \
             unmapped=0 candidates=1 carded=1 plain=0 unreadable=0",
            "  repo alpha: 1",
        ]
    );
    let got = cards(&env.home);
    assert_eq!(got.len(), 1);
    let card = &got[0];
    assert_eq!(card.repo, "alpha");
    assert_eq!(card.source, format!("session:{OMP_SID}"));
    assert_eq!(card.evidence, log.to_str().unwrap());
    assert!(
        card.body.ends_with(&format!(
            "\n\nSession {OMP_SID}: owner prompts 5, commits 1, last active 2027-01-15T08:00:00+00:00."
        )),
        "{}",
        card.body
    );
    assert!(
        card.refs.split_whitespace().any(|r| r == "abc1234"),
        "{}",
        card.refs
    );
    let calls = env.calls();
    assert_eq!(calls.len(), 1);
    assert!(
        calls[0]
            .stdin
            .starts_with("Owner: step 0 of the beta work\n\nAgent: Done with step 0."),
        "{}",
        calls[0].stdin
    );
    // the same file again is unchanged, not carded twice
    let (_, out, _) = env.sm(&["import", "sessions"]);
    assert!(out.contains("scanned=0 unchanged=1"), "{out}");
}

#[test]
fn a_continued_omp_session_needs_only_one_new_prompt_for_its_first_card() {
    let ask = |ts: &str, text: &str| {
        json!({"type": "message", "timestamp": ts,
            "message": {"role": "user", "content": [{"type": "text", "text": text}]}})
    };
    for parent in [None, Some("continuationOf"), Some("parentSession")] {
        let continued = parent.is_some();
        let env = Env::new();
        env.omp_config();
        let mut rows = omp_rows(env.repo.to_str().unwrap(), 0);
        rows.truncate(2); // the title and session rows; no commit
        if let Some(key) = parent {
            rows[1][key] = json!("01aaaaaa-4444-7444-8444-00000000000c");
        }
        // six prompts copied from the parent, dated before the session row: they count for nothing
        for n in 0..6 {
            rows.push(ask("2027-01-14T08:00:00.000Z", &format!("parent step {n}")));
        }
        rows.push(ask(OMP_TS, "one new ask"));
        let log = env
            .omp_root()
            .join("-code-beta")
            .join(format!("2027-01-15T07-00-00-000Z_{OMP_SID}.jsonl"));
        write_rows(&log, &rows, now_epoch() - 3.0 * HOUR);
        let (rc, out, err) = env.sm(&["import", "sessions"]);
        assert_eq!(rc, 0, "{err}");
        if !continued {
            assert!(out.contains("light=1"), "{out}");
            assert!(cards(&env.home).is_empty());
            continue;
        }
        assert!(out.contains("carded=1"), "{out}");
        let got = cards(&env.home);
        assert_eq!(got.len(), 1);
        assert!(got[0].body.contains("owner prompts 1,"), "{}", got[0].body);
        // one more prompt after that card is not enough for a second one
        rows.push(ask("2027-01-15T09:00:00.000Z", "a follow-up"));
        write_rows(&log, &rows, now_epoch() - 2.0 * HOUR);
        let (rc, out, err) = env.sm(&["import", "sessions"]);
        assert_eq!(rc, 0, "{err}");
        assert!(out.contains("covered=1"), "{out}");
        assert_eq!(cards(&env.home).len(), 1);
    }
}

/// (source, title, body) of each live item, by source.
fn live_items(home: &Path) -> Vec<(String, String, String, String)> {
    let conn = common::open(home);
    let mut stmt = conn
        .prepare(
            "SELECT source, title, body, id FROM items WHERE tags LIKE '%session-live%' \
             ORDER BY source",
        )
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

impl Env {
    fn omp_log(&self) -> PathBuf {
        self.omp_root()
            .join("-code-beta")
            .join(format!("2027-01-15T07-00-00-000Z_{OMP_SID}.jsonl"))
    }
}

#[test]
fn an_active_session_gets_a_live_item_that_its_card_replaces() {
    let env = Env::new();
    env.omp_config();
    let cwd = env.repo.to_str().unwrap().to_string();
    // in progress: written a minute ago, inside idle_minutes
    write_rows(&env.omp_log(), &omp_rows(&cwd, 2), now_epoch() - 60.0);
    let (rc, out, err) = env.sm(&["import", "sessions"]);
    assert_eq!(rc, 0, "{err}");
    assert!(
        out.contains("active=1") && out.contains("carded=0"),
        "{out}"
    );
    let live = live_items(&env.home);
    assert_eq!(live.len(), 1, "{live:?}");
    let (source, title, body, id) = &live[0];
    assert_eq!(source, &format!("live:{OMP_SID}"));
    assert_eq!(title, "In progress: step 0 of the beta work");
    assert!(body.contains("Owner: step 1 of the beta work"), "{body}");
    assert!(cards(&env.home).is_empty(), "a live item is not a card");
    assert!(env.calls().is_empty(), "a live item needs no model call");

    // more work: the one live item is rewritten in place, keeping its id for recall
    write_rows(&env.omp_log(), &omp_rows(&cwd, 3), now_epoch() - 30.0);
    env.sm(&["import", "sessions"]);
    let again = live_items(&env.home);
    assert_eq!(again.len(), 1, "{again:?}");
    assert_eq!(&again[0].3, id);
    assert!(
        again[0].2.contains("Owner: step 2 of the beta work"),
        "{}",
        again[0].2
    );

    // quiet: the session is judged, carded, and its live item goes; the live item covered nothing
    write_rows(&env.omp_log(), &omp_rows(&cwd, 5), now_epoch() - 2.0 * HOUR);
    let (rc, out, err) = env.sm(&["import", "sessions"]);
    assert_eq!(rc, 0, "{err}");
    assert!(out.contains("carded=1"), "{out}");
    assert!(live_items(&env.home).is_empty());
    assert_eq!(cards(&env.home).len(), 1);
}

#[test]
fn a_dry_run_or_live_off_writes_no_live_item() {
    for (extra, args) in [
        ("", &["import", "sessions", "--dry-run"][..]),
        ("live = false\n", &["import", "sessions"][..]),
    ] {
        let env = Env::new();
        env.write_config(
            &format!("{extra}omp_root = \"{}\"", env.omp_root().display()),
            "",
            Some(&env.stub.join("claude")),
        );
        write_rows(
            &env.omp_log(),
            &omp_rows(env.repo.to_str().unwrap(), 2),
            now_epoch() - 60.0,
        );
        let (rc, out, err) = env.sm(args);
        assert_eq!(rc, 0, "{err}");
        assert!(out.contains("active=1"), "{out}");
        assert!(live_items(&env.home).is_empty(), "{extra:?}");
    }
}

#[test]
fn a_session_busy_past_max_active_hours_is_carded_while_in_progress() {
    let env = Env::new();
    env.omp_config();
    write_rows(
        &env.omp_log(),
        &omp_rows(env.repo.to_str().unwrap(), 5),
        now_epoch() - 60.0,
    );
    // first seen in progress four hours ago, past the default three
    std::fs::write(
        env.home.join("capture-state.json"),
        format!(
            "{{\"live:{OMP_SID}\": {{\"since\": {}}}}}",
            now_epoch() - 4.0 * HOUR
        ),
    )
    .unwrap();
    let (rc, out, err) = env.sm(&["import", "sessions"]);
    assert_eq!(rc, 0, "{err}");
    assert!(
        out.contains("active=0") && out.contains("carded=1"),
        "{out}"
    );
    assert_eq!(cards(&env.home).len(), 1);
    // the same file, still in progress: it was judged as it is, so no live item repeats the card
    let (_, out, _) = env.sm(&["import", "sessions"]);
    assert!(out.contains("active=1"), "{out}");
    assert!(live_items(&env.home).is_empty());
    // new work starts a new active spell, with a live item again
    write_rows(
        &env.omp_log(),
        &omp_rows(env.repo.to_str().unwrap(), 6),
        now_epoch() - 30.0,
    );
    let (_, out, _) = env.sm(&["import", "sessions"]);
    assert!(out.contains("active=1"), "{out}");
    assert_eq!(live_items(&env.home).len(), 1);
}

#[test]
fn a_live_item_goes_when_its_transcript_does() {
    let env = Env::new();
    env.omp_config();
    write_rows(
        &env.omp_log(),
        &omp_rows(env.repo.to_str().unwrap(), 2),
        now_epoch() - 60.0,
    );
    env.sm(&["import", "sessions"]);
    assert_eq!(live_items(&env.home).len(), 1);
    std::fs::remove_file(env.omp_log()).unwrap();
    let (rc, _, err) = env.sm(&["import", "sessions"]);
    assert_eq!(rc, 0, "{err}");
    assert!(live_items(&env.home).is_empty());
    let state = std::fs::read_to_string(env.home.join("capture-state.json")).unwrap();
    assert!(!state.contains("live:"), "{state}");
}

#[test]
fn a_session_the_cap_stops_short_of_keeps_its_live_item() {
    let env = Env::new();
    let root = env.omp_root();
    env.write_config(
        &format!("max_per_run = 1\nomp_root = \"{}\"", root.display()),
        "",
        Some(&env.stub.join("claude")),
    );
    let cwd = env.repo.to_str().unwrap().to_string();
    let (a, b) = (
        "01aaaaaa-4444-7444-8444-0000000000a1",
        "01aaaaaa-4444-7444-8444-0000000000b2",
    );
    let log = |sid: &str| {
        root.join("-code-beta")
            .join(format!("2027-01-15T07-00-00-000Z_{sid}.jsonl"))
    };
    // both in progress; a is newer, so the pass reaches it first
    write_rows(&log(a), &omp_rows(&cwd, 5), now_epoch() - 60.0);
    write_rows(&log(b), &omp_rows(&cwd, 2), now_epoch() - 120.0);
    env.sm(&["import", "sessions"]);
    assert_eq!(live_items(&env.home).len(), 2);
    // a has been busy for four hours: it is carded, which fills max_per_run before b is reached
    let path = env.home.join("capture-state.json");
    let mut state: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    state[format!("live:{a}")]["since"] = json!(now_epoch() - 4.0 * HOUR);
    std::fs::write(&path, state.to_string()).unwrap();
    let (rc, out, err) = env.sm(&["import", "sessions"]);
    assert_eq!(rc, 0, "{err}");
    assert!(out.contains("carded=1"), "{out}");
    let live: Vec<String> = live_items(&env.home).into_iter().map(|l| l.0).collect();
    assert_eq!(live, [format!("live:{b}")]);
    let state = std::fs::read_to_string(&path).unwrap();
    assert!(state.contains(&format!("live:{b}")), "{state}");
}

#[test]
fn sms_own_card_calls_get_no_live_item() {
    let env = Env::new();
    env.omp_config();
    let cwd = env.repo.to_str().unwrap().to_string();
    // a live item from before: the next pass over a card call removes it
    write_rows(&env.omp_log(), &omp_rows(&cwd, 1), now_epoch() - 90.0);
    env.sm(&["import", "sessions"]);
    assert_eq!(live_items(&env.home).len(), 1);
    let mut rows = omp_rows(&cwd, 0);
    rows.truncate(2);
    rows.push(omp_msg(
        "user",
        json!([{"type": "text", "text": "/plan You write a session card for a memory store. \
            The input is an excerpt of one session."}]),
    ));
    write_rows(&env.omp_log(), &rows, now_epoch() - 60.0);
    let (rc, out, err) = env.sm(&["import", "sessions"]);
    assert_eq!(rc, 0, "{err}");
    assert!(out.contains("active=1"), "{out}");
    assert!(live_items(&env.home).is_empty());
}

#[test]
fn empty_or_missing_omp_root_turns_the_source_off() {
    let env = Env::new();
    env.omp_config();
    write_rows(
        &env.omp_root()
            .join("-code-beta")
            .join(format!("t_{OMP_SID}.jsonl")),
        &omp_rows(env.repo.to_str().unwrap(), 5),
        now_epoch() - 2.0 * HOUR,
    );
    // the default root has the session too, so "" reading nothing shows it is off, not defaulted
    let default_root = env
        .home
        .parent()
        .unwrap()
        .join(".omp/agent/sessions/-code-beta");
    write_rows(
        &default_root.join(format!("t_{OMP_SID}.jsonl")),
        &omp_rows(env.repo.to_str().unwrap(), 5),
        now_epoch() - 2.0 * HOUR,
    );
    // set, the source reads the session
    let (rc, out, err) = env.sm(&["import", "sessions", "--dry-run"]);
    assert_eq!(rc, 0, "{err}");
    assert!(
        out.starts_with("import sessions (dry-run): scanned=1 "),
        "{out}"
    );
    for root in [
        String::new(),
        env.tmp.join("no-such-folder").display().to_string(),
    ] {
        env.write_config(&format!("omp_root = \"{root}\""), "", None);
        let (rc, out, err) = env.sm(&["import", "sessions", "--dry-run"]);
        assert_eq!(rc, 0, "{err}");
        assert!(
            out.starts_with("import sessions (dry-run): scanned=0 "),
            "{root}: {out}"
        );
    }
}

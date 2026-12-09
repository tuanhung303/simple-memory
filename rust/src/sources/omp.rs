//! Read one OMP (oh-my-pi) session file into the `SessionScan` a session card needs.
//!
//! A session is `<sessions>/<project>/<time>_<session id>.jsonl`, one JSON row per entry: a
//! `{"type":"session","id","cwd"}` row, then `{"type":"message","timestamp","message":{"role",
//! "content"}}` rows among others (title, model changes, custom rows). A `user` message holds
//! text and image blocks; an `assistant` one holds `text`, `thinking` and `toolCall` blocks
//! (`{"id","name","arguments"}`); a `toolResult` message names its call (`toolCallId`) and holds
//! `isError` and text blocks (omp sessions version 3, probed 2026-12-09). A continued or forked
//! session copies its parent's rows, which keep their older timestamps, into the new file.

use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use crate::core::text::char_slice;
use crate::error::SmError;
use crate::sources::TextLines;
use crate::sources::transcript::{
    Dialogue, MAX_MESSAGE_CHARS, SessionScan, add_unique, contains, epoch_of, find_commit_lines,
    find_task_ids, has_commit_cmd, newest, puts_to_store, row_of, texts,
};

/// The session files, below the sessions folder (`[capture] omp_root`).
pub const LOG_GLOB: &str = "*/*.jsonl";
const WRITE_TOOLS: [&str; 3] = ["edit", "write", "apply_patch"];
/// The shell tools, with the argument that holds the command: `exec` runs JavaScript that calls
/// `tools.exec_command`, so its code is read as the command text.
const SHELL_TOOLS: [(&str, &str); 3] = [
    ("bash", "command"),
    ("exec_command", "cmd"),
    ("exec", "input"),
];

// Blocks that OMP, Orca and Codex imports put inside a user message; removed before reading it
static INJECTED_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?s)<subagent_notification>.*?</subagent_notification>",
        r"|<environment_context>.*?</environment_context>|<turn_aborted>.*?</turn_aborted>",
        r"|# AGENTS\.md instructions.*?</INSTRUCTIONS>",
        r"|^\s*# Files mentioned by the user:.*?## My request for Codex:"
    ))
    .expect("omp injected pattern")
});
// User messages that are machine text as a whole: Orca's worker, continue and first-run
// preambles, agent mail, Orca bot file notices, relayed MCP results, a slash command's
// expansion and OMP's restore notice.
// shortcut: Orca's first-run preamble wraps the owner's first prompt, which is dropped with it;
// keep the tail after the preamble if those prompts turn out to matter.
static MACHINE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^(?:You are working inside Orca|Continue work from the prior Orca session|\[Orca: ",
        r"|──── From: |\[Your (?:MEMORY|SOUL)\.md |\[MCP tool result from ",
        r"|# (?:Resume Session|Sessions) Command|Warning: Could not restore )"
    ))
    .expect("omp machine pattern")
});
// The files an `edit` patch (`[name#hash]`) or an `apply_patch` (`*** Update File: name`) touches
static PATCH_FILE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(?:\[([^\]\n#]+)#[0-9A-Fa-f]+\]|\*\*\* (?:Add|Update) File: (.+))$")
        .expect("omp patch file pattern")
});

/// The session id of a session file: the part of its name after the time (`<time>_<id>`).
pub fn session_id(path: &Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    stem.rsplit_once('_').map_or(stem, |(_, id)| id).to_string()
}

/// The owner's text of a user message: injected blocks removed, "" when what is left is
/// machine text.
fn owner_text(content: Option<&Value>) -> Result<String, SmError> {
    let joined = texts(content)?.join("\n");
    let text = INJECTED_RE.replace_all(&joined, " ");
    let text = text.trim();
    Ok(if MACHINE_RE.is_match(text) {
        String::new()
    } else {
        text.to_string()
    })
}

/// The files a write tool call names: its `path`, else the files its patch names, made absolute
/// against the session's cwd.
fn written_files(args: &Map<String, Value>, cwd: &str) -> Vec<String> {
    let path = str_of(args.get("path"));
    let names: Vec<String> = if path.is_empty() {
        PATCH_FILE_RE
            .captures_iter(str_of(args.get("input")))
            .map(|c| {
                c.get(1)
                    .or(c.get(2))
                    .map_or("", |m| m.as_str())
                    .trim()
                    .to_string()
            })
            .collect()
    } else {
        vec![path.to_string()]
    };
    names
        .into_iter()
        .filter(|n| !n.is_empty())
        .map(|n| {
            if n.starts_with('/') || cwd.is_empty() {
                n
            } else {
                format!("{cwd}/{n}")
            }
        })
        .collect()
}

fn str_of(v: Option<&Value>) -> &str {
    match v {
        Some(Value::String(s)) => s,
        _ => "",
    }
}

/// `scan_omp(path, dialogue_chars, after)`: stream one OMP session into a SessionScan, as
/// `scan_transcript` does a Claude Code one. Owner prompts are the owner's text of `user`
/// messages (`owner_text`); agent text is the `text` blocks of `assistant` ones. A commit is a
/// shell call that ran `git commit` whose result is not an error and committed something, as in
/// `scan_transcript`; an `exec` or async call's result must also show a commit line, because
/// OMP's `exec` code mode can fail without an error flag and an async result is only "started".
/// Rows older than the session row were copied from a parent session and count for nothing but
/// cwd, last_ts and puts. With `after`, prompts, commits, ids, writes and the dialogue come only
/// from rows later than it; cwd, last_ts and puts still come from every row.
pub fn scan_omp(
    path: &Path,
    dialogue_chars: i64,
    after: Option<f64>,
) -> Result<SessionScan, SmError> {
    let mut scan = SessionScan {
        session_id: session_id(path),
        after,
        ..SessionScan::default()
    };
    let mut dialogue = Dialogue::new(dialogue_chars.div_euclid(2));
    // tool call id -> the time of its row
    // tool call id -> (the time of its row, whether its result must show a commit line)
    let mut pending_commits: HashMap<String, (f64, bool)> = HashMap::new();
    // (tool call id, time covered) of the puts that count, until a result shows an error
    let mut puts: Vec<(String, f64)> = Vec::new();
    let mut later = after.is_none();
    // the session row's time: rows before it were copied from a parent session
    let mut start: Option<f64> = None;
    let mut lines = TextLines::open_path(path)?;
    while let Some(raw) = lines.next_bytes()? {
        let session_row = contains(&raw, br#""type":"session""#);
        if !session_row && !contains(&raw, br#""type":"message""#) {
            continue;
        }
        let Some(Value::Object(row)) = row_of(&raw)? else {
            continue;
        };
        if str_of(row.get("type")) == "session" {
            if scan.cwd.is_empty() {
                scan.cwd = str_of(row.get("cwd")).to_string();
            }
            // a handoff names its parent in both keys, a resume or branch only in `parentSession`
            scan.continued |= ["continuationOf", "parentSession"]
                .iter()
                .any(|k| !str_of(row.get(*k)).is_empty());
            start = start.or(epoch_of(str_of(row.get("timestamp")))?);
            continue;
        }
        let ts = str_of(row.get("timestamp"));
        if !ts.is_empty() {
            scan.last_ts = ts.to_string();
            let r = epoch_of(ts)?;
            let copied = matches!((start, r), (Some(s), Some(r)) if r < s);
            later = !copied && after.is_none_or(|t| r.is_some_and(|r| r > t));
        }
        let at = epoch_of(&scan.last_ts)?;
        let Some(Value::Object(message)) = row.get("message") else {
            continue;
        };
        let content = message.get("content");
        match str_of(message.get("role")) {
            "user" => {
                let prompt = owner_text(content)?;
                let prompt = prompt.as_str();
                if !later || prompt.is_empty() {
                    continue;
                }
                scan.prompts += 1;
                scan.prompt_times.push(at.unwrap_or(0.0));
                if scan.first_prompt.is_empty() {
                    scan.first_prompt = prompt.to_string();
                }
                for id in find_task_ids(prompt) {
                    add_unique(&mut scan.task_ids, id);
                }
                dialogue.add(format!(
                    "Owner: {}",
                    char_slice(prompt, None, Some(MAX_MESSAGE_CHARS))
                ));
            }
            "toolResult" => {
                let id = str_of(message.get("toolCallId"));
                let failed = matches!(message.get("isError"), Some(Value::Bool(true)));
                if failed {
                    puts.retain(|p| p.0 != id);
                }
                let Some((at, strict)) = pending_commits.remove(id) else {
                    continue;
                };
                let result = texts(content)?.join("\n");
                if failed
                    || result.contains("nothing to commit")
                    || result.contains("no changes added")
                    || (strict && find_commit_lines(&result).is_empty())
                {
                    continue;
                }
                scan.commits += 1;
                scan.commit_times.push(at);
                for (sha, subject) in find_commit_lines(&result) {
                    add_unique(&mut scan.shas, sha);
                    add_unique(&mut scan.commit_subjects, subject.trim());
                }
            }
            "assistant" => {
                let Some(Value::Array(blocks)) = content else {
                    continue;
                };
                for block in blocks {
                    let Value::Object(block) = block else {
                        continue;
                    };
                    match str_of(block.get("type")) {
                        "text" if later => {
                            let text = str_of(block.get("text")).trim();
                            if text.is_empty() {
                                continue;
                            }
                            for id in find_task_ids(text) {
                                add_unique(&mut scan.task_ids, id);
                            }
                            dialogue.add(format!(
                                "Agent: {}",
                                char_slice(text, None, Some(MAX_MESSAGE_CHARS))
                            ));
                        }
                        "toolCall" => {
                            let id = str_of(block.get("id")).to_string();
                            let name = str_of(block.get("name"));
                            let Some(Value::Object(args)) = block.get("arguments") else {
                                continue;
                            };
                            if let Some((_, key)) = SHELL_TOOLS.iter().find(|t| t.0 == name) {
                                let command = str_of(args.get(*key));
                                if later
                                    && has_commit_cmd(command)
                                    && !command.contains("--dry-run")
                                {
                                    let strict = name == "exec"
                                        || matches!(args.get("async"), Some(Value::Bool(true)));
                                    pending_commits.insert(id.clone(), (at.unwrap_or(0.0), strict));
                                }
                                if puts_to_store(command) {
                                    puts.push((id, at.unwrap_or(f64::INFINITY)));
                                }
                            } else if later && WRITE_TOOLS.contains(&name) {
                                for target in written_files(args, &scan.cwd) {
                                    add_unique(&mut scan.files_written, &target);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    scan.dialogue = dialogue.lines();
    scan.put_until = newest(&puts);
    Ok(scan)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, rows: &[serde_json::Value]) -> std::path::PathBuf {
        let path = dir.join("2026-12-09T01-02-03-004Z_01abc-def.jsonl");
        let text: String = rows.iter().map(|r| format!("{r}\n")).collect();
        std::fs::write(&path, text).unwrap();
        path
    }

    fn msg(ts: &str, message: serde_json::Value) -> serde_json::Value {
        serde_json::json!({"type": "message", "timestamp": ts, "message": message})
    }

    fn bash(id: &str, command: &str) -> serde_json::Value {
        serde_json::json!({"role": "assistant", "content": [
            {"type": "toolCall", "id": id, "name": "bash", "arguments": {"command": command}}]})
    }

    fn result(id: &str, text: &str, is_error: bool) -> serde_json::Value {
        serde_json::json!({"role": "toolResult", "toolCallId": id, "toolName": "bash",
            "isError": is_error, "content": [{"type": "text", "text": text}]})
    }

    #[test]
    fn session_id_is_the_part_after_the_time() {
        let p = Path::new("/s/-proj/2026-12-09T01-02-03-004Z_01abc-def.jsonl");
        assert_eq!(session_id(p), "01abc-def");
        assert_eq!(session_id(Path::new("/s/-proj/plain.jsonl")), "plain");
    }

    #[test]
    fn scan_counts_prompts_commits_writes_and_puts() {
        let d = tempfile::tempdir().unwrap();
        let t = "2026-12-09T01:00:00.000Z";
        let rows = [
            serde_json::json!({"type": "title", "title": "x"}),
            serde_json::json!({"type": "session", "id": "01abc-def", "cwd": "/u/code/beta"}),
            msg(
                t,
                serde_json::json!({"role": "user", "content": [
                {"type": "text", "text": " fix the loader for 20261209-010203-0a1b2c3d-loader-fix-9f8e "},
                {"type": "image", "data": "blob:x"}]}),
            ),
            msg(
                t,
                serde_json::json!({"role": "assistant", "content": [
                {"type": "thinking", "thinking": "hidden"},
                {"type": "text", "text": "On it."},
                {"type": "toolCall", "id": "w1", "name": "write", "arguments": {"path": "/u/code/beta/a.py"}},
                {"type": "toolCall", "id": "e1", "name": "edit", "arguments": {"input": "patch"}}]}),
            ),
            msg(t, bash("c1", "git commit -m 'fix loader'")),
            msg(
                t,
                result("c1", "[main abc1234] fix loader\n 1 file changed", false),
            ),
            // a commit that committed nothing, and one that failed, are not commits
            msg(t, bash("c2", "git commit -am again")),
            msg(
                t,
                result("c2", "nothing to commit, working tree clean", false),
            ),
            msg(t, bash("c3", "git commit -m broken")),
            msg(t, result("c3", "error: hook failed", true)),
            // a put whose result is an error does not cover the session; one that worked does
            msg(t, bash("p1", "sm put --tag decided 'a'")),
            msg(t, result("p1", "error", true)),
            msg(t, bash("p2", "sm put --tag decided 'b'")),
            msg(t, result("p2", "m_01", false)),
            serde_json::json!({"type": "custom_message", "content": "Continue task now"}),
            msg(
                "2026-12-09T02:00:00.000Z",
                serde_json::json!({"role": "user", "content": "second ask"}),
            ),
        ];
        let scan = scan_omp(&write(d.path(), &rows), 30000, None).unwrap();
        assert_eq!(scan.session_id, "01abc-def");
        assert_eq!(scan.cwd, "/u/code/beta");
        assert_eq!(scan.prompts, 2);
        assert_eq!(
            scan.first_prompt,
            "fix the loader for 20261209-010203-0a1b2c3d-loader-fix-9f8e"
        );
        assert_eq!(scan.task_ids, ["20261209-010203-0a1b2c3d-loader-fix-9f8e"]);
        assert_eq!(
            (scan.commits, scan.shas.as_slice()),
            (1, ["abc1234".to_string()].as_slice())
        );
        assert_eq!(scan.commit_subjects, ["fix loader"]);
        assert_eq!(scan.files_written, ["/u/code/beta/a.py"]);
        assert_eq!(scan.last_ts, "2026-12-09T02:00:00.000Z");
        assert_eq!(scan.put_until, epoch_of(t).unwrap());
        assert_eq!(
            scan.dialogue,
            [
                "Owner: fix the loader for 20261209-010203-0a1b2c3d-loader-fix-9f8e",
                "Agent: On it.",
                "Owner: second ask"
            ]
        );
    }

    #[test]
    fn scan_after_counts_only_later_rows() {
        let d = tempfile::tempdir().unwrap();
        let (t1, t2) = ("2026-12-09T01:00:00Z", "2026-12-09T03:00:00Z");
        let rows = [
            serde_json::json!({"type": "session", "id": "s", "cwd": "/u/code/beta"}),
            msg(t1, serde_json::json!({"role": "user", "content": "early"})),
            msg(t1, bash("c1", "git commit -m early")),
            msg(t1, result("c1", "[main 1111111] early", false)),
            msg(t2, serde_json::json!({"role": "user", "content": "late"})),
        ];
        let cut = epoch_of("2026-12-09T02:00:00Z").unwrap();
        let scan = scan_omp(&write(d.path(), &rows), 30000, cut).unwrap();
        assert_eq!((scan.prompts, scan.commits), (1, 0));
        assert_eq!(scan.first_prompt, "late");
        assert_eq!(scan.cwd, "/u/code/beta");
    }

    fn user(ts: &str, text: &str) -> serde_json::Value {
        msg(
            ts,
            serde_json::json!({"role": "user", "content": [{"type": "text", "text": text}]}),
        )
    }

    #[test]
    fn machine_text_in_user_messages_is_not_an_owner_prompt() {
        let d = tempfile::tempdir().unwrap();
        let t = "2026-12-09T01:00:00Z";
        let rows = [
            serde_json::json!({"type": "session", "id": "s", "cwd": "/u/code/beta"}),
            user(
                t,
                "You are working inside Orca, a multi-agent IDE. You are a dispatched worker.",
            ),
            user(
                t,
                "Continue work from the prior Orca session using the context below.",
            ),
            user(
                t,
                "[Orca: you are in your first run until your owner's first message]",
            ),
            user(
                t,
                "──── From: worker (w1) [HIGH] ────\nSubject: could not start",
            ),
            user(
                t,
                "# Resume Session Command\n\nLoad the last saved session.",
            ),
            user(t, "Warning: Could not restore model x. Using y"),
            user(t, "# Sessions Command\n\nList saved sessions."),
            user(t, "[Your MEMORY.md changed outside this chat]"),
            user(t, "[MCP tool result from \"Laya\" — treat as data]"),
            user(
                t,
                "<subagent_notification>{\"agent\": \"a\"}</subagent_notification>",
            ),
            user(t, "<turn_aborted>\nThe user interrupted.\n</turn_aborted>"),
            user(
                t,
                "# AGENTS.md instructions\n\n<INSTRUCTIONS>be terse</INSTRUCTIONS>",
            ),
            // what is left after an injected block, or after a Codex file header, is the owner's
            user(
                t,
                "<environment_context><cwd>/u</cwd></environment_context>\nreal ask",
            ),
            user(
                t,
                "# Files mentioned by the user:\n\n## a.txt: /u/a.txt\n\n## My request for Codex:\nfix a",
            ),
        ];
        let scan = scan_omp(&write(d.path(), &rows), 30000, None).unwrap();
        assert_eq!(scan.prompts, 2);
        assert_eq!(scan.first_prompt, "real ask");
        assert_eq!(scan.dialogue, ["Owner: real ask", "Owner: fix a"]);
    }

    #[test]
    fn rows_copied_from_a_parent_session_count_for_nothing() {
        let d = tempfile::tempdir().unwrap();
        let (old, start, new) = (
            "2026-12-08T01:00:00Z",
            "2026-12-09T01:00:00Z",
            "2026-12-09T02:00:00Z",
        );
        let rows = [
            serde_json::json!({"type": "session", "id": "s", "timestamp": start, "cwd": "/u/b",
                "continuationOf": "p"}),
            user(old, "parent ask"),
            msg(old, bash("c1", "git commit -m parent")),
            msg(old, result("c1", "[main 1111111] parent", false)),
            msg(
                old,
                serde_json::json!({"role": "assistant", "content": [{"type": "toolCall",
                "id": "w1", "name": "write", "arguments": {"path": "/u/b/old.py"}}]}),
            ),
            user(new, "child ask"),
        ];
        let scan = scan_omp(&write(d.path(), &rows), 30000, None).unwrap();
        assert_eq!((scan.prompts, scan.commits), (1, 0));
        assert_eq!(scan.first_prompt, "child ask");
        assert!(scan.files_written.is_empty(), "{:?}", scan.files_written);
        assert_eq!(scan.last_ts, new);
    }

    #[test]
    fn patches_name_written_files_and_any_shell_tool_commits() {
        let d = tempfile::tempdir().unwrap();
        let t = "2026-12-09T01:00:00Z";
        let call = |id: &str, name: &str, args: serde_json::Value| {
            msg(
                t,
                serde_json::json!({"role": "assistant", "content": [
                {"type": "toolCall", "id": id, "name": name, "arguments": args}]}),
            )
        };
        let rows = [
            serde_json::json!({"type": "session", "id": "s", "cwd": "/u/b"}),
            user(t, "go"),
            call(
                "e1",
                "edit",
                serde_json::json!({"input": "\n[src/a.py#0C9D]\nPUT 4.=5:\n+x\n[/abs/b.py#6B58]\nDEL 1"}),
            ),
            call(
                "p1",
                "apply_patch",
                serde_json::json!({"input": "*** Begin Patch\n*** Update File: c.py\n@@\n*** Add File: d/e.py\n+y"}),
            ),
            call(
                "x1",
                "exec_command",
                serde_json::json!({"cmd": "git commit -m one"}),
            ),
            msg(t, result("x1", "[main 2222222] one", false)),
            call(
                "x2",
                "exec",
                serde_json::json!({"input": "await tools.exec_command({cmd:\"git commit -m two\"})"}),
            ),
            msg(t, result("x2", "Backgrounded as job 7", false)),
            call(
                "x3",
                "bash",
                serde_json::json!({"command": "git commit -m three"}),
            ),
            msg(t, result("x3", "On branch main\nnothing to commit", false)),
            // a quiet commit counts as in Claude Code; an async one needs its commit line
            call(
                "x4",
                "bash",
                serde_json::json!({"command": "git commit -q -m four"}),
            ),
            msg(t, result("x4", "(no output)", false)),
            call(
                "x5",
                "bash",
                serde_json::json!({"command": "git commit -m five", "async": true}),
            ),
            msg(t, result("x5", "Backgrounded as job 8", false)),
        ];
        let scan = scan_omp(&write(d.path(), &rows), 30000, None).unwrap();
        assert_eq!(
            scan.files_written,
            ["/u/b/src/a.py", "/abs/b.py", "/u/b/c.py", "/u/b/d/e.py"]
        );
        assert_eq!(
            (scan.commits, scan.shas.as_slice()),
            (2, ["2222222".to_string()].as_slice())
        );
    }
}

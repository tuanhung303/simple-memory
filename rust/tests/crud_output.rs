//! Text output of `sm query`, `sm show` and `sm retire` that agents read: the query text budget
//! grows with the hits, the query header keeps only what picks a hit, `next:` offers `sm show`,
//! the default limit is 6, `sm show` drops empty and repeated lines, and a retire reason may hold
//! a comma.
//!
//! Every fixture uses made-up names (`anvil`, `basalt`, `walrus`, `okapi`) and runs against a
//! scratch `SIMPLE_MEMORY_HOME`.

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use common::{git, open, scratch, sm, write};
use serde_json::Value;
use simple_memory::core::item::Item;
use simple_memory::store::items::put_item;

const TS: &str = "2026-10-25T10:00:00+00:00";
const NO_CATCH_UP: &str = "[catch_up]\nenabled = false\n";

fn home_with(cfg: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let (d, home) = scratch();
    write(&home.join("config.toml"), &format!("{NO_CATCH_UP}{cfg}"));
    (d, home)
}

fn seed(home: &Path, it: Item) {
    put_item(&open(home), &it.post_init(), None).unwrap();
}

fn fact(id: &str, repo: &str, body: &str) -> Item {
    let mut it = Item::bare(id, repo, "fact", "", body, "decided");
    it.as_of = TS.to_string();
    it
}

/// The snippet lines of `sm query` text output, without their two-space indent.
fn snippets(out: &str) -> Vec<&str> {
    out.lines().filter_map(|l| l.strip_prefix("  ")).collect()
}

fn headers(out: &str) -> Vec<&str> {
    out.lines().filter(|l| l.starts_with("[m_")).collect()
}

/// A one-line body of `n` chars that starts with `walrus <i>`.
fn long_body(i: usize, n: usize) -> String {
    let mut body = format!("walrus {i} ");
    while body.chars().count() < n {
        body.push_str("plain filler words for a long body. ");
    }
    body.chars()
        .take(n)
        .collect::<String>()
        .trim_end()
        .to_string()
}

// ---------------------------------------------------------------- A1 text budget per hit

#[test]
fn query_text_budget_grows_with_the_hits() {
    let (_d, home) = home_with("");
    for i in 1..=8 {
        seed(
            &home,
            fact(&format!("m_a{i}"), "anvil", &long_body(i, 1200)),
        );
    }
    // 8 hits: the budget is 8 * 600 = 4800 chars, so no snippet is squeezed under 300
    let (code, out, err) = sm(
        &home,
        &["query", "walrus", "--repo", "anvil", "--limit", "8"],
    );
    assert_eq!(code, 0, "{err}");
    let s = snippets(&out);
    assert_eq!(s.len(), 8, "{out}");
    for snip in &s {
        assert!(snip.chars().count() > 300, "{} chars: {out}", snip.len());
    }
    assert!(out.chars().count() <= 4800, "{}", out.chars().count());
    // 4 hits: 4 * 600 = 2400, the old fixed budget, so the output stays within 2400 chars
    let (_, out4, _) = sm(
        &home,
        &["query", "walrus", "--repo", "anvil", "--limit", "4"],
    );
    assert_eq!(snippets(&out4).len(), 4, "{out4}");
    assert!(out4.chars().count() <= 2400, "{}", out4.chars().count());
    assert!(snippets(&out4).iter().all(|s| s.ends_with("...")), "{out4}");
}

#[test]
fn query_text_keeps_a_whole_2000_char_body_for_one_hit() {
    let (_d, home) = home_with("");
    let body = long_body(1, 2000);
    seed(&home, fact("m_b1", "basalt", &body));
    let (code, out, err) = sm(&home, &["query", "walrus", "--repo", "basalt"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(snippets(&out), vec![body.as_str()], "{out}");
}

// ---------------------------------------------------------------- A2 slim header, A3 next:

fn three_days_ago() -> (String, String) {
    let t = chrono::Utc::now() - chrono::Duration::days(3);
    (
        t.format("%Y-%m-%dT%H:%M:%S+00:00").to_string(),
        t.format("%Y-%m-%d").to_string(),
    )
}

/// A decision tagged decided, 3 days old, with a source and one ref.
fn seed_decision(home: &Path, as_of: &str) {
    // title 25 chars + body 25 chars = 50 chars, ceil(50 / 4) = 13 tokens
    let mut it = Item::bare(
        "m_d1",
        "anvil",
        "decision",
        "walrus okapi rollout plan",
        "walrus okapi rollout plan",
        "decided",
    );
    it.as_of = as_of.to_string();
    it.source = "manual:note-1".to_string();
    it.refs = "ADR-7".to_string();
    seed(home, it);
}

#[test]
fn query_text_header_shows_the_date_and_the_match_reason_only() {
    let (_d, home) = home_with("[scopes]\n\"acme/globex\" = [\"repo:anvil\"]\n");
    let (as_of, day) = three_days_ago();
    seed_decision(&home, &as_of);
    let (code, out, err) = sm(&home, &["query", "walrus okapi zebra", "--repo", "anvil"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        headers(&out),
        vec![format!(
            "[m_d1] #1 repo=anvil kind=decision tag=decided as_of={day} ~13 tok why=terms:2/3 refs=ADR-7"
        )],
        "{out}"
    );
    // a scope bias is not in the header otherwise, so it stays
    let (_, scoped, _) = sm(
        &home,
        &[
            "query",
            "walrus okapi zebra",
            "--repo",
            "anvil",
            "--bias",
            "scope:acme/globex",
        ],
    );
    assert_eq!(
        headers(&scoped),
        vec![format!(
            "[m_d1] #1 repo=anvil kind=decision tag=decided as_of={day} ~13 tok why=terms:2/3,bias:scope:acme/globex refs=ADR-7"
        )],
        "{scoped}"
    );
}

#[test]
fn query_json_keeps_every_field_of_a_hit() {
    let (_d, home) = home_with("");
    let (as_of, _) = three_days_ago();
    seed_decision(&home, &as_of);
    let (code, out, err) = sm(
        &home,
        &[
            "query",
            "walrus okapi zebra",
            "--repo",
            "anvil",
            "--format",
            "json",
        ],
    );
    assert_eq!(code, 0, "{err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    let hit = &v["results"][0];
    let keys: Vec<&str> = hit
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "rank", "id", "repo", "kind", "tag", "as_of", "status", "title", "snippet", "refs",
            "tokens", "why"
        ]
    );
    assert_eq!(hit["as_of"], Value::from(as_of));
    assert_eq!(
        hit["why"]["bias"],
        serde_json::json!(["decision", "decided"])
    );
    assert_eq!(
        v["next"],
        serde_json::json!(["sm show m_d1", "sm related m_d1"])
    );
}

#[test]
fn query_text_next_line_offers_show_only() {
    let (_d, home) = home_with("");
    let (as_of, _) = three_days_ago();
    seed_decision(&home, &as_of);
    let (code, out, err) = sm(&home, &["query", "walrus okapi", "--repo", "anvil"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.lines().last(), Some("next: sm show m_d1"), "{out}");
}

// ---------------------------------------------------------------- A4 default limit

fn hook_prompt(home: &Path, stdin: &str) -> (i32, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sm"));
    cmd.args(["hook", "prompt"])
        .env("HOME", home.parent().unwrap_or(home))
        .env("SIMPLE_MEMORY_HOME", home)
        .env_remove("SM_PROMPT_HOOK")
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn sm hook");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let out = child.wait_with_output().expect("wait sm hook");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8(out.stdout).expect("utf-8 stdout"),
        String::from_utf8(out.stderr).expect("utf-8 stderr"),
    )
}

#[test]
fn query_prints_six_hits_by_default_and_the_hook_keeps_four() {
    // no `limit` under [prompt_hook]: the hook runs on its own default
    let (d, home) = home_with("[prompt_hook]\nmodel = \"none\"\nlocal_min_idf = 0.0\n");
    for i in 0..10 {
        seed(
            &home,
            fact(
                &format!("m_q{i}"),
                "anvil",
                &format!("walrus okapi quagga note {i}"),
            ),
        );
    }
    let (code, out, err) = sm(&home, &["query", "walrus", "--repo", "anvil"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(headers(&out).len(), 6, "{out}");

    let (_, help, _) = sm(&home, &["query", "--help"]);
    assert!(
        help.contains("Maximum snippets to print (default: 6)"),
        "{help}"
    );

    let repo = d.path().join("anvil");
    std::fs::create_dir_all(&repo).unwrap();
    git(&["init", "-q", repo.to_str().unwrap()]);
    let payload = serde_json::json!({
        "prompt": "what about walrus okapi quagga notes",
        "cwd": repo.to_str().unwrap(),
    })
    .to_string();
    let (code, out, err) = hook_prompt(&home, &payload);
    assert_eq!(code, 0, "{err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    let ctx = v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    let injected = ctx.lines().filter(|l| l.starts_with("[m_q")).count();
    assert_eq!(injected, 4, "{ctx}");
}

// ---------------------------------------------------------------- B1 sm show

#[test]
fn show_drops_empty_lines_the_active_status_and_a_title_the_body_repeats() {
    let (_d, home) = home_with("");
    let mut it = Item::bare(
        "m_s1",
        "anvil",
        "fact",
        "Walrus pool size",
        "Walrus pool size is 16 per worker.",
        "decided",
    );
    it.as_of = TS.to_string();
    seed(&home, it);
    let (code, out, err) = sm(&home, &["show", "m_s1"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "id: m_s1\nrepo: anvil\nkind: fact\ntag: decided\nas_of: 2026-10-25T10:00:00+00:00\n\n\
         Walrus pool size is 16 per worker.\n"
    );
}

#[test]
fn show_keeps_a_title_that_differs_and_every_filled_field() {
    let (_d, home) = home_with("");
    let mut it = Item::bare(
        "m_s2",
        "anvil",
        "fact",
        "Okapi pool",
        "Walrus pool size is 16 per worker.",
        "verified",
    );
    it.as_of = TS.to_string();
    it.evidence = "load test run 3".to_string();
    it.source = "manual:note-2".to_string();
    it.refs = "ADR-7".to_string();
    it.tags = "pool".to_string();
    seed(&home, it);
    let (code, out, err) = sm(&home, &["show", "m_s2"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "id: m_s2\nrepo: anvil\nkind: fact\ntitle: Okapi pool\ntag: verified\n\
         evidence: load test run 3\nas_of: 2026-10-25T10:00:00+00:00\nsource: manual:note-2\n\
         refs: ADR-7\ntags: pool\n\nWalrus pool size is 16 per worker.\n"
    );
}

#[test]
fn show_prints_the_status_of_a_superseded_item() {
    let (_d, home) = home_with("");
    seed(&home, fact("m_s3", "anvil", "walrus pool was 8"));
    seed(&home, fact("m_s4", "anvil", "walrus pool is 16"));
    let (code, _, err) = sm(&home, &["supersede", "m_s3", "m_s4"]);
    assert_eq!(code, 0, "{err}");
    let (code, out, err) = sm(&home, &["show", "m_s3"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "id: m_s3\nrepo: anvil\nkind: fact\ntag: decided\nas_of: 2026-10-25T10:00:00+00:00\n\
         status: superseded\nsuperseded_by: m_s4\n\nwalrus pool was 8\n"
    );
}

// ---------------------------------------------------------------- C1 retire reason

#[test]
fn retire_turns_each_comma_of_the_reason_into_a_semicolon() {
    let (_d, home) = home_with("");
    seed(&home, fact("m_r1", "anvil", "walrus note one"));
    seed(&home, fact("m_r2", "anvil", "walrus note two"));
    let (code, _, err) = sm(&home, &["retire", "m_r1", "--reason", "dup of X, see Y,Z"]);
    assert_eq!(code, 0, "{err}");
    let (_, out, _) = sm(&home, &["show", "m_r1"]);
    assert_eq!(
        out,
        "id: m_r1\nrepo: anvil\nkind: fact\ntag: decided\nas_of: 2026-10-25T10:00:00+00:00\n\
         tags: retired:dup of X; see Y;Z\nstatus: superseded\nretired: dup of X; see Y;Z\n\n\
         walrus note one\n"
    );
    // an empty reason is still `manual`
    let (code, _, err) = sm(&home, &["retire", "m_r2", "--reason", ""]);
    assert_eq!(code, 0, "{err}");
    let (_, out, _) = sm(&home, &["show", "m_r2"]);
    assert_eq!(
        out,
        "id: m_r2\nrepo: anvil\nkind: fact\ntag: decided\nas_of: 2026-10-25T10:00:00+00:00\n\
         tags: retired:manual\nstatus: superseded\nretired: manual\n\nwalrus note two\n"
    );
}

// ---------------------------------------------------------------- S7 fix round

#[test]
fn show_and_query_drop_a_title_whose_spacing_differs_from_the_body() {
    let (_d, home) = home_with("");
    let mut it = Item::bare(
        "m_w1",
        "anvil",
        "fact",
        "Walrus  pool\tsize",
        "Walrus pool size is 16 per worker.",
        "decided",
    );
    it.as_of = TS.to_string();
    seed(&home, it);
    let (code, out, err) = sm(&home, &["show", "m_w1"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "id: m_w1\nrepo: anvil\nkind: fact\ntag: decided\nas_of: 2026-10-25T10:00:00+00:00\n\n\
         Walrus pool size is 16 per worker.\n"
    );
    let (code, out, err) = sm(&home, &["query", "walrus pool", "--repo", "anvil"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(snippets(&out), ["Walrus pool size is 16 per worker."]);
}

#[test]
fn related_lines_show_the_date_like_query_and_list() {
    let (_d, home) = home_with("");
    let mut a = fact("m_r1", "anvil", "Walrus pool size is 16.");
    a.refs = "R-71".to_string();
    seed(&home, a);
    let mut b = fact("m_r2", "anvil", "Walrus pool drains first.");
    b.refs = "R-71".to_string();
    seed(&home, b);
    let (code, out, err) = sm(&home, &["related", "m_r1"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out.lines().nth(1).unwrap(),
        "[m_r2] #1 repo=anvil kind=fact tag=decided as_of=2026-10-25 ~7 tok rel=refs shared=R-71"
    );
}

#[test]
fn list_text_keeps_the_fixed_budget_for_a_page_of_twenty() {
    let (_d, home) = home_with("");
    for i in 0..20 {
        seed(
            &home,
            fact(&format!("m_l{i:02}"), "anvil", &long_body(i, 1000)),
        );
    }
    let (code, out, err) = sm(&home, &["list", "--repo", "anvil", "--format", "text"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(headers(&out).len(), 20);
    // 20 headers take most of the 2,400 chars, so each text gets the MIN_TEXT_CHARS floor
    let lens: Vec<usize> = snippets(&out).iter().map(|s| s.chars().count()).collect();
    assert_eq!(lens, [80; 20]);
}

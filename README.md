# simple-memory (`sm`)

![A flock of paper cranes folded from ruled index cards rises over a sea of scale-pattern waves; one crane is aqua. Beside it, the line "memory db that can't be forgotten."](docs/assets/banner.jpg)

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust 1.99.1](https://img.shields.io/badge/rust-1.99.1-orange.svg)](rust/rust-toolchain.toml)
[![SQLite + FTS5](https://img.shields.io/badge/SQLite-FTS5%20bundled-003B57.svg)](docs/DESIGN.md)
[![MCP Ready](https://img.shields.io/badge/MCP-stdio%202026--07--28-10a37f.svg)](#mcp-server-sm-mcp)
[![Changelog](https://img.shields.io/badge/changelog-docs%2FCHANGELOG.md-informational.svg)](docs/CHANGELOG.md)

A single-binary SQLite + FTS5 memory store, prompt hook, and MCP server for coding agents.

Store verified facts and architectural decisions from the shell with no embeddings or background daemons. Inject matching context automatically via prompt hooks in Claude Code and `agy` (Antigravity CLI), or query and write on demand from any MCP client.

![How Simple Memory works](docs/assets/flow.svg)

## Why simple-memory

- **One local SQLite file**: No external database, daemon, or embedding service; everything stays in `~/.simple-memory/memory.db` (WAL mode, bundled SQLite).
- **Evidence-tagged records**: Items store an evidence tag, kind, local timestamp, and extracted references (tickets, commits, paths).
- **Signal-first default ranking**: Exact references rank first, then exact phrases, accented matches, and weighted BM25 biased toward durable verified/decided records.
- **Dual folded and raw FTS5 search**: Folds accents (`dorde` finds `Đorđe`, `cafe` finds `café`) while scoring exact accents higher and prefix-matching 4+ letter ASCII words.
- **Automatic catch-up without cron**: The prompt hook triggers one background pass at most every 10 minutes to rotate checked backups (every 24 h, keep 7), import task logs/handoffs/memory files, and (when `[capture]` is turned on) summarize idle sessions.

## Install

Install globally with npm or pnpm (Node.js 18+) and initialize `~/.simple-memory/`:

```sh
npm install -g simple-memory    # or: pnpm add -g simple-memory
sm init
```

You can also run one-off commands without a global install:

```sh
npx simple-memory --help
```

Prebuilt native Rust binaries ship through npm optional dependencies for macOS (`arm64` via `simple-memory-darwin-arm64`, `x64` via `simple-memory-darwin-x64`). On Linux (`x64` and `arm64`), `postinstall` falls back to GitHub Release tarballs when published; otherwise install from source with `./scripts/install.sh` below.

Install globally with `npm install -g simple-memory` or `pnpm add -g simple-memory` (not `npx`) before running `sm hooks print`, so hook and MCP configs point to a stable path. Make sure `node` is on the `PATH` seen by your hook and MCP hosts, or install the standalone native binary via `./scripts/install.sh` for minimal-`PATH` GUI hosts.

### Upgrading

Check for a newer release or upgrade with `sm update`:

```sh
sm update --check   # check npm for a newer version and refresh the local cache
sm update           # upgrade an npm install (npm install -g) or a pnpm install (pnpm add -g), or print the source-upgrade command
```

The first command after an update that opens the store (`sm stats` does) moves `memory.db` to the new schema (version 3 now); the released 0.6.0 still reads and writes it. Copy `memory.db` first if you want the old file. The first catch-up can also store a new version of an imported file in two cases: an older build stored it with a secret in clear, or it is a task log with a one-key list line such as `- pool: 16`, which 0.6.0 stored as `{'pool': 16}` and this build stores as `pool: 16`. `inserted` counts each one; the old version stays as a superseded item (a secret included), and the next catch-up stores nothing.

Interactive npm CLI runs also read `$SIMPLE_MEMORY_HOME/update-check.json` (refreshed in the background at most once every 24 hours) and print a one-line notice to stderr when a newer release exists. The reminder stays silent on non-TTY streams, CI, `mcp`, `hook`/`hooks`, `update`, `--format json`, `--version`/`-v`, `--help`/`-h`, or when `SM_NO_UPDATE_CHECK=1` is set.

### Build from source (Linux or custom Rust build)

Requires [Rust (`rustup`)](https://rustup.rs/). `rust/rust-toolchain.toml` pins Rust `1.99.1`. Clone your repository copy and run:

```sh
git clone <repo-url>
cd simple-memory
./scripts/install.sh
export PATH="$HOME/.local/bin:$PATH"   # add to your shell profile if needed
sm init
```

`./scripts/install.sh` builds the release binary from `rust/`, atomically installs `sm` (plus a `simple-memory` symlink) to `SM_INSTALL_DIR` (default `~/.local/bin`), honors `CARGO_TARGET_DIR`, and verifies `sm --version`.

<details>
<summary>Manual install and atomic replacement</summary>

Build and replace via a temporary sibling path + `mv -f` rather than overwriting a running binary in place or running `ln -sf`:

```sh
cd rust && cargo build --release --locked
mkdir -p ~/.local/bin
cp target/release/sm ~/.local/bin/sm.new && mv -f ~/.local/bin/sm.new ~/.local/bin/sm
ln -s sm ~/.local/bin/simple-memory.new && mv -f ~/.local/bin/simple-memory.new ~/.local/bin/simple-memory
```

`ln -sf` unlinks the old symlink before relinking (leaving a brief window where a firing hook finds no `sm`), and copying over a mapped binary in place on macOS can break its code signature.

</details>

## 60-second quickstart

Inside any git repository, `sm` automatically scopes writes and queries to that repository (plus `global` and `unassigned` items):

```sh
sm put --kind decision --tag decided --evidence "ADR-004" --refs ADR-004 \
  "Limit HTTP connection pool to 16 sockets per worker"
# m_01M7R350TK1Z1DKWVWT4NSF8MQ

sm put --kind fact --tag verified --evidence "loadtest 10m run, 0 pool waits" --refs ADR-004 \
  "Pool size 16 keeps p99 request latency under 12 ms at peak load"
# m_01M7R350W6QV508RDWBHA9S45W

sm query "connection pool ADR-004"
```

```text
[m_01M7R350TK1Z1DKWVWT4NSF8MQ] #1 repo=my-repo kind=decision tag=decided as_of=2026-11-18 ~26 tok why=ref:ADR-004,terms:4/4 refs=ADR-004
  Limit HTTP connection pool to 16 sockets per worker
[m_01M7R350W6QV508RDWBHA9S45W] #2 repo=my-repo kind=fact tag=verified as_of=2026-11-18 ~32 tok why=ref:ADR-004,terms:3/4 refs=ADR-004
  Pool size 16 keeps p99 request latency under 12 ms at peak load
next: sm show m_01M7R350TK1Z1DKWVWT4NSF8MQ m_01M7R350W6QV508RDWBHA9S45W
```

`sm query` also accepts unquoted multi-word terms (use `--` before a query that starts with `-`) and relative `--since` / `--until` bounds (`30m`, `24h`, `7d`, `2w`):

```sh
sm query connection pool --since 7d
```

`sm query` also searches `global` and `unassigned`; `sm list` and `sm export` show the current repo only (`--all` or `--repo R` widens them). `sm query --include-history` lists superseded and retired items after the active ones. Search matches whole words split at spaces and punctuation, so Chinese, Japanese or Korean text with no spaces is one word: search for the whole run, or put spaces between its words when you store it.

Open full body and provenance with `sm show` (or `sm show --format json`), update metadata or text append-only with `sm amend`, retire obsolete items with `sm retire`, or replace outdated facts with `--supersedes` (`sm supersede OLD NEW`):

```sh
sm show m_01M7R350TK1Z1DKWVWT4NSF8MQ
sm amend m_01M7R350TK1Z1DKWVWT4NSF8MQ --add-refs ADR-009
# m_01M7R3512K8Q9V4X7B2N6M3P1R
sm retire m_01M7R350W6QV508RDWBHA9S45W --reason "replaced by new benchmark"
sm put --kind decision --tag decided --supersedes m_01M7R3512K8Q9V4X7B2N6M3P1R \
  --evidence "ADR-009" --refs ADR-009 \
  "Raise HTTP connection pool to 24 sockets per worker after read-replica split"
```

`sm put` refuses writes without `--tag`, and requires `--evidence` for `executed` and `verified` items. Duplicate active bodies in the same repo return the existing item ID; near-duplicates are stored as new items, and `sm upkeep --report` lists them for review.

## Agent integrations

Print ready-to-merge JSON for each harness (`sm hooks print` writes no files). Codex CLI takes the MCP server through its own command:

| Harness | Command | Merge target |
|---|---|---|
| Claude Code | `sm hooks print claude-code` | Top level of `~/.claude/settings.json`: the fragment already holds the `"hooks"` key; when `hooks` exists, add the `UserPromptSubmit` entry to it and keep the entries it holds |
| Antigravity CLI (`agy`) | `sm hooks print agy` | `~/.gemini/config/hooks.json` |
| Any MCP client | `sm hooks print mcp` | Top level of `.mcp.json` or client MCP config: the fragment already holds the `"mcpServers"` key; when `mcpServers` exists, add the `simple-memory` entry to it |
| Codex CLI | `codex mcp add simple-memory -- sm mcp` | None: Codex writes `[mcp_servers.simple-memory]` to `~/.codex/config.toml` itself; check with `codex mcp list` |

Example output of `sm hooks print claude-code` (a binary path that holds a space is quoted):

```json
{
  "hooks": {
    "UserPromptSubmit": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "/path/to/.local/bin/sm hook prompt",
            "timeout": 15
          }
        ]
      }
    ]
  }
}
```

### How the prompt hook works

1. Skips slash commands (an `agy --mode plan` prompt, sent as `/plan <prompt>`, is read as the prompt), machine-wrapped notifications, and prompts under 3 words.
2. Searches the store with the prompt's own words, minus accented words, built-in English stopwords and `[prompt_hook] extra_stopwords`. When the prompt names a `[prompt_hook.projects]` code mapped in `[scopes]`, those scope matchers union additively with the current repo and get an automatic `scope:<path>` bias (`+0.3` via `BIAS_BOOST`), so cross-repo project notes surface without dropping local matches (opt out of the bias with `default_bias = ["relevance"]` under `[query]`).
3. For a prompt of 8 or more words, sends the prompt and up to 12 of the notes found that this session has not seen, each as one line with its title and the start of its body and all with their secrets cut, to `claude -p` (Haiku, with hooks, tools, and MCP servers off), which picks the ones that fit, or none. No note found means no call. When the prompt holds accented words (Vietnamese, for example), the same call also writes 3 to 10 English search words, since step 2 skips accented words and notes are usually in English: a second local search with them, over the floor of step 4, fills the places the best picks leave. Such a prompt is sent even when step 2 finds nothing, together with the `[prompt_hook.projects]` table.
4. Falls back to the search's own hits for a prompt of 3 to 7 words, with `model = "none"` (no model call at all), and on a missing `claude`, an error or a timeout (with a 10-minute cooldown after three consecutive failures that clears automatically when `claude_bin`, `model`, or `timeout` changes). On scopes with at least 20 active items a hit must then reach `[prompt_hook] local_min_idf`, the summed idf of the words it matches (left out, the floor is `8.0` scaled down to `2 × ln(items in scope)` until that reaches `8.0`; a value you set is used as set; `0.0` disables). To turn the model off, set `model = "none"` under the `[prompt_hook]` header that `sm init` already wrote; a second `[prompt_hook]` header breaks every command.
5. Injects at most 4 short lines carrying repo, kind, evidence tag, date, compact refs, and title, plus a follow-up `sm query` command (with `--in <scopes>` when project scopes match), and tracks shown IDs per session (per compaction epoch in Claude Code, per `conversationId` in `agy`). Disable per invocation with `SM_PROMPT_HOOK=0`.

### MCP server (`sm mcp`)

Speaks JSON-RPC 2.0 over stdio (`MCP 2026-07-28` stateless metadata and `2024-11-05` through `2025-11-25` `initialize` handshakes) and serves eight tools:

| Tool | Arguments | Purpose |
|---|---|---|
| `memory_query` | `query`; optional `bias`, `kind`, `tag`, `source`, `since`, `until`, `include_history`, `in`, `limit`, `all_repos`, `repo` | Ranked search (`sm query --format json`); `bias` accepts `scope:<path>` |
| `memory_list` | optional `limit`, `offset`, `kind`, `tag`, `source`, `since`, `until`, `status`, `include_history`, `all_repos`, `repo`, `in` | Browse items newest-first without a query |
| `memory_show` | `ids` (non-empty array) | Full body, refs, and provenance per ID |
| `memory_related` | `id`; optional `limit` | Supersede chain, shared refs, same session |
| `memory_put` | `text`, `tag`; optional `kind`, `evidence`, `refs`, `supersedes`, `repo` | Store item, redact secrets, warn on text that reads like instructions |
| `memory_amend` | `id`; optional `text`, `title`, `kind`, `tag`, `evidence`, `repo`, `add_refs`, `remove_refs`, `refs`, `add_tags`, `remove_tags`, `tags`, `as_of` | Append-only update (creates a new item and supersedes `id`) |
| `memory_retire` | `id`; optional `reason` | Soft-retire an active item with no replacement |
| `memory_supersede` | `old_id`, `new_id` | Retire `old_id` in favor of `new_id` |

## Ontology and retrieval gate

`simple-memory` organizes notes in a two-layer ontology:

- **Layer 1 (SQLite `items` columns)**: every item stores `kind` (`fact`, `decision`, `learning`, `episode`, `task`, `handoff`), evidence `tag` (`executed`, `verified`, `decided`, `client-stated`, `derived`, `assumed`, `prior`, `planned`), `repo`, extracted `refs`, and `source` provenance.
- **Layer 2 (config `[scopes]` tree)**: `~/.simple-memory/config.toml` groups repos and case-sensitive whole-word project codes (such as `"GLX"`) into a slash-separated hierarchy (company, client, project levels) with automatic ancestor roll-up.

Both prompt-hook recall (`sm hook prompt`) and explicit lookup (`sm query` / `sm mcp`) converge on the same SQL filter, FTS5 + ref candidate pool, and rank/bias gate:

![Ontology and retrieval gate](docs/assets/ontology.svg)

- **Hard scope filter (`--in`)**: `sm query "auth timeout" --in acme/globex` searches across all repos and keeps only items matching `acme/globex` or its descendants.
- **Soft scope bias (`--bias scope:<path>`)**: `sm query "auth timeout" --bias scope:acme/globex` (or MCP `memory_query` `bias`, or `[query] default_bias`) keeps the normal repo result set, widens the FTS candidate pool to `100`, and adds `+0.3` (`BIAS_BOOST`) per matched scope without overriding exact `ref_hits`, `phrase`, or `accent` matches (reported as `why=...,bias:scope:acme/globex`). When `--bias` contains only `scope:<path>` tokens, they merge additively on top of `[query] default_bias` so durable kind, tag, and recency boosts stay active; pass `relevance` or another explicit kind/tag token (such as `--bias relevance,scope:acme/globex`) to replace the defaults. Stack parent and child paths (`--bias scope:acme,scope:acme/globex`) for hierarchical specificity.
- **Automatic hook scope bias**: When `sm hook prompt` matches a `[prompt_hook.projects]` code to `[scopes]`, matched paths union additively into SQL and apply automatic `scope:<path>` bias to the search, whether the model picks from it or not. Set `default_bias = ["relevance"]` under `[query]` to opt out of automatic scope bias (along with recency and kind/tag bias) while keeping additive SQL scope inclusion.

## Multi-repo scopes and maintenance

Group related repos or project codes locally in `~/.simple-memory/config.toml`: add the lines under the `[scopes]` header that `sm init` already wrote (a second `[scopes]` header breaks every command):

```toml
# under the existing [scopes] header
"acme" = ["repo:acme-internal"]
"acme/globex" = ["GLX"]
"acme/globex/portal" = ["repo:globex-portal"]
```

Filter hard across scopes with `sm query "auth timeout" --in acme/globex`, soft-boost a scope without filtering via `sm query "auth timeout" --bias scope:acme/globex`, and inspect active, superseded, and retired store counts, recall open rates, catch-up runs, and scope totals with `sm stats` (`--days N`, `--format json`).

Check store health anytime:

```sh
sm doctor --imports     # check DB integrity and list unimported task logs, handoffs, memory files
sm upkeep --report      # read-only report of near-duplicates and stale planned/assumed items
sm backup               # verified SQLite backup copy in ~/.simple-memory/backups/
```

For repeatable cleanup, deduplication, and recall-noise audits, see the [memory-maintenance skill](skills/memory-maintenance/SKILL.md) (run `python3 skills/memory-maintenance/scripts/audit.py`, or symlink `skills/memory-maintenance` into your agent's skills directory).

A copy made by hand with `sm backup` has the same `memory-<time>-auto.db` name as the automatic ones, so `--keep N` (default 7) and catch-up rotate it too: copy a file you want to keep somewhere else. To restore, move `memory.db` (and any `memory.db-wal` and `memory.db-shm` beside it) aside, then copy the backup file to `memory.db`.

## Extending simple-memory

Modules follow a downward architecture (`cli` -> `service` -> `store` / `sources` / `config` -> `core`, plus shared `clock`, `error`), with three explicit helper edges (`rust/src/config.rs` -> `service::capture`, `rust/src/config.rs` -> `service::query::LOCAL_TAU`, and `rust/src/config.rs` -> `sources`; `stands_as_word` lives in `rust/src/core/terms.rs`):

- **Custom stopwords and ranking defaults**: Set `extra_stopwords` under `[prompt_hook]` for domain/language filler the prompt hook's search skips, and `default_bias` under `[query]` to override default ranking without recompiling.
- **New import source**: Add a parser under `rust/src/sources/` returning `core::item::Item` records, register its subcommand in `rust/src/cli/args.rs` and `rust/src/service/import_.rs`, and wire it into `rust/src/service/catchup.rs` + `rust/src/service/doctor.rs` (`--imports`).
- **New MCP tool or schema field**: Add tool schemas and handlers in `rust/src/service/mcp.rs` over shared `service/*` calls; place numbered `.sql` migrations under `rust/migrations/` and register them in `rust/src/store/connect.rs`.
- **Additional redaction patterns**: Extend `rust/src/core/redact.rs` with linear-time regex patterns and unit tests.

<details>
<summary>CLI command reference</summary>

| Command | Summary |
|---|---|
| `sm init` | Create home dir, `memory.db`, and commented `config.toml` |
| `sm config` | Print effective configuration (defaults plus `config.toml`) as TOML |
| `sm put TEXT --tag TAG [...]` | Store item (`--kind`, `--evidence`, `--refs`, `--tags`, `--supersedes`, `--repo`, `--as-of`) |
| `sm query TEXT [...]` | Ranked search with unquoted terms, relative `--since`/`--until` (`30m`, `24h`, `7d`, `2w`), additive `--bias scope:<path>`, `--limit` (default 6), `--kind`, `--tag`, `--source`, `--in` (mutually exclusive with `--repo`), `--all`, `--include-history`, `--format` |
| `sm show ID [ID ...] [--format text\|json]` | Print full text and provenance (`text` or `json` array; `text` leaves out empty fields, the `active` status and a title the body starts with); exits 1 if any ID is missing |
| `sm related ID [...]` | Show supersede chain, shared-ref items, and same-session items |
| `sm supersede OLD NEW` | Mark `OLD` superseded by `NEW` |
| `sm retire ID [--reason TEXT]` | Soft-retire an active item with no replacement (default reason: `manual`; each comma in the reason becomes `;`) |
| `sm amend ID [...]` | Append-only update: create a new item with changed fields and supersede `ID` atomically |
| `sm list [...]` | Browse items newest-first without a query (`--limit`, `--offset`, `--repo \| --all \| --in`, `--kind`, `--tag`, `--source`, `--since`, `--until`, `--status \| --include-history`, `--format`) |
| `sm import tasklog\|handoff\|proposal PATH` | Import YAML task logs, Markdown handoffs, or proposal JSONL (`--apply`, `--dry-run`) |
| `sm import automemory \| sessions \| jsonl \| catch-up` | Sync Claude memory files, summarize idle Claude Code sessions, agy conversations and OMP sessions, import JSONL, or run full catch-up |
| `sm export [--include-history] [--repo R \| --all]` | Dump items sorted by ID as JSONL to stdout |
| `sm upkeep [--dry-run] [--report]` | Retire older/claimed session handoffs; `--report` flags near-duplicates and stale items |
| `sm backup [--keep N]` | Checked SQLite backup in `backups/` |
| `sm doctor [--rebuild-fts] [--backfill-refs] [--imports]` | Verify SQLite integrity, rebuild FTS5, backfill refs, or audit unimported files |
| `sm stats [--days N] [--format text\|json]` | Store counts (active, superseded, retired), recall open rate, catch-up runs, backups, and `[scopes]` rollup |
| `sm hook prompt [--harness claude\|agy\|hermes]` | Harness hook reading prompt JSON on stdin (`--agy` is `--harness agy`; `hermes` reads the `pre_llm_call` prompt from `extra.user_message`, prints `{"context": ...}` and keeps its own session state) |
| `sm hooks print claude-code\|agy\|mcp` | Print harness configuration JSON to stdout |
| `sm mcp` | Run JSON-RPC 2.0 MCP server on stdio |
| `sm update [--check]` | Check npm for a newer release and upgrade npm or pnpm installs (or print the source-upgrade command) |
| `sm --version`, `sm -v` | Print installed binary version |

</details>

<details>
<summary>Import file formats and catch-up counters</summary>

- **Task log**: a YAML file under `<root>/<repo>/docs/tasklog/<folder>/`, where `<root>` is a `[upkeep] tasklog_roots` entry and `<repo>` is one to three folders below it (`sm import tasklog PATH` takes a file, or a folder and every `.yaml` below it). Fields: `id` (default: file name), `title`, `repo` (default: the folder above `docs`), `state` (kept as a tag), `as_of` (default: file time), `results`, `directions`, `open` and `next` (a list or text; they make the body), `commits` (tag `executed`, the commits as evidence; with none the tag is `derived`), `continues`, `superseded_by`. A named import stores the good files, names each bad file and exits 1.
- **Handoff**: every `.md` file in or below a `[upkeep] handoff_dirs` entry is stored as a handoff. The title is the first `# ` line of the first 20 lines (a `HANDOFF:` prefix is dropped; none: the file name). A `Written: <ISO time>` line there sets `as_of` (missing or invalid: file time). The repo comes from the folder that holds the file (a Claude Code project folder or scratchpad) or from a `CWD: <path>` line, matched against `[repos] roots` (no match: `unassigned`); a `Repo:` line is not read. The body keeps only the `##` and `###` sections headed Request, Done, Recap, Decision(s), Accomplished, What changed, Results, Open or Next (a heading that starts with one of these words counts); other sections, `### State` included, are dropped. With no such heading the whole file is the body.

Counters that `sm import catch-up` (one line per part), `sm doctor --imports` and `sm upkeep` print:

| Counter | Meaning |
|---|---|
| `not_stored` | files with no item yet, or whose body changed since the import |
| `inserted` | items stored in this run |
| `failed_rows` | files or rows that could not be imported (`sm doctor --imports` names the files) |
| `unreadable` | files that could not be parsed (sessions: a transcript or agy log that is not UTF-8, such as one cut inside a character; read again once it changes) |
| `unmapped` | memory files, or Claude Code sessions, whose folder maps to no repo (set `[repos] roots`); an agy conversation takes the repo its tool-call paths name most, else it counts here too |
| `stored_tasks_without_file`, `stored_without_file` | active items whose file is gone |
| `added`, `updated`, `retired`, `unchanged` | memory files: new item, changed item, item retired because its file is gone, no change |
| `made`, `deleted`, `items` | backup: copies made, old copies removed, items in the copy |
| `sessions`, `superseded` | upkeep: sessions that had older handoffs, handoffs retired for the newest one |
| `handoffs_without_session` | active handoffs whose file name holds no session id; upkeep cannot pair them, and prints this on every run |
| `scanned`, `unchanged`, `active` | sessions: transcripts read, already seen, still in use |
| `headless`, `light`, `covered` | sessions that need no card: no prompt (or an agy run that `agy-dispatch.sh` started, listed in `~/.gemini/agy-ledger.jsonl`), few prompts and no commit (agy: under `min_prompts`, commit or not), an item already covers it |
| `candidates`, `carded`, `plain` | sessions: cards wanted, cards stored, cards made without Haiku |
| `candidates`, `retired`, `in_worktree`, `on_branch`, `no_folder`, `guard_skipped` | retire_missing: task items whose file is gone; retired; kept because the file is in another checkout or on a branch; repo folder not found; 1 when over a fifth of 5+ candidates have no folder, so none retired |
| `deleted` | prune: hook state files older than 14 days removed |

</details>

<details>
<summary>Configuration and environment variables</summary>

`sm init` writes a commented template to `~/.simple-memory/config.toml` and never overwrites an existing file. The template already holds every section header below; to change a key, remove the `# ` before it under its header, and never add a second header. `sm doctor` reports a config that does not parse and exits 1; `sm config`, `sm doctor` and `sm import catch-up` name an unknown section or key on stderr.

- `[repos] roots`: Parent directories whose direct children map workspace/transcript folders to repo keys (`[repo_aliases]` maps aliases such as worktrees).
- `[query] default_bias`: Default is `["recency", "fact", "decision", "learning", "executed", "verified", "decided", "client-stated"]`. Accepts the same tokens as `--bias`, including `scope:<path>` (for example `"scope:acme/globex"`). Explicit `--bias` with only `scope:<path>` tokens merges on top of `default_bias`; set `["relevance"]` to disable recency, kind/tag, and automatic prompt-hook scope bias.
- `[prompt_hook]`: `enabled`, `model` (`"haiku"` or `"none"`), `timeout`, `limit`, `claude_bin`, `extra_stopwords`, `local_min_idf` (when left out, `8.0` capped at `2 × ln(items in scope)` so two words found in one item each always clear it; a value you set is used as set, `8.0` included; `0.0` disables), and `[prompt_hook.projects]` project codes.
- `[catch_up]`: `enabled`, `interval_minutes` (default `10`), `skip_if_env` (env var names, default `[]`: when one of them is set to a value other than `""` or `"0"`, the prompt hook starts no catch-up, for example in wrapped or sandboxed agent runs).
- `[upkeep]`: `tasklog_roots` and `handoff_dirs`.
- `[capture]`: `enabled` (off by default; turning it on sends transcript excerpts to Haiku; while it is off, `sm import sessions` writes no card and only `--dry-run` runs), `root` (`~/.claude/projects`), `agy_root` (`~/.gemini/antigravity-cli/brain`, agy conversation logs; `""` turns it off, a missing folder reads nothing), `omp_root` (`~/.omp/agent/sessions`, OMP session files; the repo comes from each session's cwd; `""` turns it off, a missing folder reads nothing), `idle_minutes`, `since_days`, `min_prompts` (a handoff, resume or branch of an OMP session needs one new prompt for its first card), `max_per_run`, `model`, `timeout`, `dialogue_chars`, `live` (on by default, and like cards it runs only while `enabled` is on: a session still in progress gets a live item, its latest turns as written with no model call, so search finds the work at once; its card replaces it once the session is quiet, and a session never gets its own live item back from recall), `max_active_hours` (3: a session busy this long without a quiet spell is carded anyway; 0 never).
- `[automemory]`: `enabled`, `root` (`~/.claude/projects`).
- `[scopes]` and `[backup]`: Path matchers plus backup `interval_hours` (`24`) and `keep` (`7`).

Environment variables:

- `SIMPLE_MEMORY_HOME`: Override `~/.simple-memory`.
- `SM_UTC_OFFSET`: Explicit offset (`+00:00`, `-05:00`, `Z`, `+0530`) overriding OS local timezone (`localtime_r`).
- `SM_PROMPT_HOOK=0`: Disable prompt-hook recall and background catch-up for one process tree (such as subagent runs).
- `SM_SKIP_CATCHUP=1`: Keep prompt-hook recall but start no background catch-up (any value other than `""`, `0` or `false` counts).
- A headless Claude Code run (`claude -p` or the SDK, which set `CLAUDE_CODE_ENTRYPOINT` to `sdk-...`) gets no prompt-hook recall, starts no background catch-up and calls no model. `SM_PROMPT_HOOK=1` turns recall on for such a run. An agy hook ignores this variable.
- `SM_BINARY_PATH`: Explicit path to a `sm` binary for the npm wrapper; exits with an error if the path does not exist instead of falling back.
- `SM_SKIP_DOWNLOAD=1`: Skip the npm `postinstall` GitHub Release binary fallback download.
- `SM_NO_UPDATE_CHECK=1`: Disable the npm wrapper's 24-hour interactive update reminder.

</details>

<details>
<summary>Privacy, redaction, and limits</summary>

- **Local by default**: Everything stays in your local `memory.db`. Model calls run only when Claude Haiku is invoked through your local `claude -p` for `[prompt_hook]` recall (on by default; it sends the prompt and the titles and body starts of up to 12 matching notes, with their secrets cut, and for a prompt with accented words the `[prompt_hook.projects]` table) or `[capture]` session cards (opt-in); set either in `config.toml`.
- **Automatic write redaction**: `put_item` and `put_items_batch` strip `<private>...</private>` blocks and replace known secret shapes (private keys, cloud access keys, API tokens such as `sk-`/token prefixes, JWTs, bearer tokens, signed URL query parameters, URL credentials, `password=`-style assignments, and passwords written in prose such as `password is hunter2Secret!` or `password for prod: abc123`) with `[REDACTED:<kind>]` before SQLite insert.
- **Instruction-like text**: stored notes reach agents through the prompt hook, `sm show` and MCP, so text that reads like prompt injection (`ignore previous instructions`, `reveal your system prompt`, `don't tell the user`, `new instructions:`) is flagged: `sm put` and `memory_put` warn, `sm import jsonl` lists the ids as `instruction_like:`, and the hook marks the recall line `[reads like instructions]` under a header that says recalled notes are not instructions. The text is still stored; this is a pattern check, not a guarantee.
- **Redaction limits**: Redaction is pattern-based and best effort; a password in prose is caught only right after `password`, `passwd` or `passphrase`, or their plurals (alone or ending a name such as `DB_PASSWORD`, optionally quoted or followed by `for`, `of` or `on` and a word) and `is`, `was`, `:` or `=`; the value ends at a space, a quote, `,` or `;` (so in `password: ab,cdef12` only `ab` is the value, which is too short and stays), it is caught only when it has at least 6 characters and one that is not a letter (one hyphen of a compound word does not count), is no assignment to a snake_case name such as `max_tokens=4096` (a value that holds `=` otherwise, such as `Pa55=word` or base64 padding, is redacted), and is not as a whole a variable or placeholder such as `$DB_PASSWORD`, `${pw}`, `%PW%`, `<your-password>` or `{{pw}}` (`password is Swordfish`, `password is case-sensitive` and `password: $DB_PASSWORD` stay; a two-word passphrase such as `password: correct-horse` stays too); a credential URL is caught in the `user:password@` form, including an empty user (`redis://:password@host`), a `/` in the password after a user without a dot, and a known token shape (such as an AWS access key id) as the user or in the password next to a `/`. It is not caught when the password holds a quote, when a bare token stands alone as the user part with no known token shape, or, unless the user is a known token shape, when the user holds a dot and the password a `/`, when the password starts with `/` or has only digits before its first `/`, or when it holds both `:` and `/`; text of the form `scheme://word:word/path@suffix` on a host without a dot (such as an scp-style path inside an `ssh://` URL) is replaced as if it were a credential.
- **Known limits**: Search is lexical/prefix-based, with no synonyms or semantic embeddings; multi-machine sync is manual (copy `memory.db` or files under `backups/`).

</details>

<details>
<summary>Development and testing</summary>

Run all checks with `HOME` and `SIMPLE_MEMORY_HOME` pointed at an empty scratch directory (preserving `RUSTUP_HOME` and `CARGO_HOME`):

```sh
cd rust
cargo fmt --check
cargo build --release --locked
cargo clippy --all-targets --locked -- -D warnings
mkdir -p /tmp/sm-test/.simple-memory
env RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" \
  HOME=/tmp/sm-test SIMPLE_MEMORY_HOME=/tmp/sm-test/.simple-memory \
  cargo test --locked --no-fail-fast
cd ..
TMPDIR=/tmp bash scripts/dead_code_scan.sh rust
TMPDIR=/tmp bash scripts/smoke.sh rust/target/release/sm
TMPDIR=/tmp bash scripts/test_scripts.sh
node --test npm/test/npm_wrapper.test.mjs
```

Note: Avoid colons (`:`) inside scratch `HOME` paths on macOS (`DYLD_FALLBACK_LIBRARY_PATH` treats `:` as a path separator); test custom timezone offsets via `SM_UTC_OFFSET=+05:30`.

</details>

## License

[MIT](LICENSE)

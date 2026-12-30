# Simple Memory architecture (`docs/DESIGN.md`)

`simple-memory` (`sm`) is a single-binary Rust CLI (`rust/`, built with Rust `1.99.1` and bundled SQLite) designed to balance three costs for coding-agent memory: fast capture, predictable lexical ranking, and zero-daemon maintenance.

## Design trade-offs

| Axis | Decision | Trade-off |
|---|---|---|
| Write path | Single transaction via `sm put`, `sm amend`, `sm retire`, or batch importers (`tasklog`, `handoff`, `automemory`, `capture`), redacting secrets before SQLite write | Agents must supply an evidence `--tag` (and `--evidence` for `executed` / `verified`); `sm amend` is append-only (new ULID + supersede in one transaction) |
| Retrieval | Exact ref match > word-boundary phrase > accented hit > BM25 scaled by (bias + recency), active-first under `--include-history`, match-centered snippets (`rust/src/core/rank.rs` `match_snippet`), absolute or relative `--since`/`--until` (`sm_epoch`), `--source` prefix ranges (`items_source`), and newest-first `sm list` | No vector index and no synonym expansion: a query finds the words it holds |
| Maintenance | Detached one-pass `sm import catch-up` launched by `sm hook prompt` every `[catch_up] interval_minutes` (default `10`), plus explicit `sm doctor` / `sm upkeep` | Near-duplicate prose stays until `sm supersede`, `sm retire`, or `sm upkeep --report` review; `sm put` returns the existing ID for an exact duplicate body and warns on nothing else |

## Storage and dual FTS5 indexes

All state lives in `$SIMPLE_MEMORY_HOME/memory.db` (default `~/.simple-memory/memory.db`) in SQLite WAL mode with `foreign_keys = ON`. Schema migrations `rust/migrations/0001_init.sql`, `0002_indexes.sql`, `0003_dedupe_per_file.sql` and `0004_items_raw_external_content.sql` (versioned via `PRAGMA user_version = 4`) create `items`, dual FTS5 tables, triggers, and secondary indexes on `(status, repo)`, `source`, and partial `superseded_by WHERE superseded_by IS NOT NULL`:

```sql
CREATE TABLE items (
  id            TEXT PRIMARY KEY,   -- m_<ulid>, or legacy:<id>
  repo          TEXT NOT NULL,      -- git repo key, 'global', or 'unassigned'
  kind          TEXT NOT NULL,      -- fact, decision, learning, episode, task, handoff
  title         TEXT NOT NULL,
  body          TEXT NOT NULL,
  refs          TEXT NOT NULL DEFAULT '',
  tags          TEXT NOT NULL DEFAULT '',
  source        TEXT NOT NULL DEFAULT '',
  tag           TEXT NOT NULL,      -- executed, verified, decided, client-stated, derived, assumed, prior, planned (legacy: n/a)
  evidence      TEXT NOT NULL DEFAULT '',
  as_of         TEXT NOT NULL,      -- ISO 8601 local timestamp (SM_UTC_OFFSET or OS localtime_r)
  status        TEXT NOT NULL DEFAULT 'active',  -- active or superseded
  superseded_by TEXT,
  content_hash  TEXT NOT NULL
);
-- one active body per repo among items no file backs; a task log or handoff item (task:*, handoff:*), or one amended by hand (amended:task:*, amended:handoff:*), dedupes only within its own source
CREATE UNIQUE INDEX items_dedupe ON items(repo, content_hash,
  CASE WHEN substr(source, 1, 5) = 'task:' OR substr(source, 1, 8) = 'handoff:'
    OR substr(source, 1, 13) = 'amended:task:' OR substr(source, 1, 16) = 'amended:handoff:'
    THEN source ELSE '' END) WHERE status = 'active';
```

SQLite `INSERT`/`UPDATE`/`DELETE` triggers keep two FTS5 virtual tables synchronized inside every write transaction:

1. `items_fold` (`tokenize='unicode61'`): indexes output of deterministic SQL function `sm_fold` (replaces `Đ`/`đ` -> `d`, decomposes NFD, strips combining marks) across `refs`, `title`, `tags`, `body`. Ensures `dorde` matches `Đorđe` and `cafe` matches `café`.
2. `items_raw` (`tokenize='unicode61 remove_diacritics 0'`, `content='items'`): an index only, which reads `title` and `body` from `items`; preserves diacritics on both so accented queries rank exact-accent hits higher without using a stemmer (`porter` is avoided because it conflates distinct words across non-English text; 4+ ASCII letter words use FTS prefix terms `"word"*` instead).

## Ontology and retrieval gate

Retrieval operates over a two-layer ontology: SQLite `items` columns (`kind`, evidence `tag`, `repo`, `refs`, `source`, `as_of`) plus the hierarchical `[scopes]` tree in `~/.simple-memory/config.toml` (company, client, and project levels with automatic ancestor roll-up mapping to `"repo:<name>"` or case-sensitive whole-word codes such as `"GLX"`). Both entry surfaces converge on `rust/src/store/search.rs` and `rust/src/core/rank.rs`:

![Ontology and retrieval gate](assets/ontology.svg)

## Ranking and default bias

`rust/src/core/rank.rs` (`strip_bool_words`, `score_candidates`) strips standalone uppercase `OR`/`AND` tokens from the query (a word that starts with `-`, and hyphenated tokens such as `rate-limit`, stay query words), extracts reference tokens (`refs`), builds an `OR` FTS5 query, gathers top candidates from both FTS indexes plus exact ref matches (`FTS_CANDIDATE_LIMIT = 50`, widened to `BIASED_CANDIDATE_LIMIT = 100` whenever any tag, kind, or `scope:<path>` bias is active), adds the top matches of the `AND` form of a query of two or more terms (so an item that holds every term is not cut by one-term matches), and sorts descending by:

```text
(active, ref_hits, phrase_hit, accent_hit, score, as_of_epoch, id)
```

where `active = u8::from(item.status == "active")` keeps active items ahead of superseded and retired rows when `--include-history` is enabled (with no change on default active-only queries), normalized BM25 uses column weights `refs = 10.0`, `title = 5.0`, `tags = 3.0`, `body = 1.0`, and:

```text
score = bm25_scaled * (1 + recency_boost + 0.3 * matched_bias_count + accent_boost) * legacy_factor * unassigned_factor + current_repo_boost
```

- `legacy_factor`: `0.85` (`LEGACY_FACTOR`) for a legacy item that was never reorganized, else `1.0`; `unassigned_factor`: `0.75` (`UNASSIGNED_FACTOR`) for an item in repo `unassigned`, else `1.0`. Both scale the scored term, so each costs the same share of the score at any BM25 scale; `current_repo_boost` (`CURRENT_REPO_BOOST = 0.05`) still adds.

- `recency_boost`: `0.3 * 0.5^(age_days / 30.0)` when `"recency"` is in active bias (`RECENCY_MAX_BOOST = 0.3`, `RECENCY_HALF_LIFE_DAYS = 30.0`).
- `DEFAULT_BIAS`: `["recency", "fact", "decision", "learning", "executed", "verified", "decided", "client-stated"]`, scaling normalized BM25 by `1.6x` (+ recency) for durable verified/decided facts/decisions/learnings, `1.3x` (+ recency) for durable derived items or executed tasks, and `1.0x` (+ recency) for ephemeral `handoff`/`episode` notes (`bm25_scaled = 1.0` when `max_rel` is `0.0`).
- `scope:<path>` bias: `parse_bias` normalizes the `scope:` prefix to lowercase while preserving `<path>` case (for example `--bias scope:acme/GLX`), resolving matchers from `[scopes]` on demand (`rust/src/service/query.rs::resolve_scope_biases`). When explicit `--bias` contains only `scope:<path>` tokens, `rust/src/service/query.rs::prepare` merges them additively on top of `[query] default_bias` (passing `relevance` or any explicit kind, tag, or recency token keeps replacement behavior, such as `--bias relevance,scope:acme/GLX`). Each matched `scope:<path>` appends to `bias_hits`, adding `+0.3` (`BIAS_BOOST`) to the BM25 multiplier (outranking `CURRENT_REPO_BOOST = 0.05` at comparable BM25 without overriding exact `ref_hits`, `phrase`, or `accent`), widens the FTS pool to `BIASED_CANDIDATE_LIMIT = 100`, emits `why=bias:scope:<path>` (and JSON `why.bias`), and evaluates word matchers via `rust/src/core/terms.rs::stands_as_word` for exact parity with SQL `sm_word`.
- Overridable globally in `~/.simple-memory/config.toml` under `[query] default_bias` or per call via `--bias` (including `scope:<path>`; `--bias relevance` disables recency and tag/kind boosts while still permitting explicit `--bias relevance,scope:<path>`, and `[query] default_bias = ["relevance"]` also suppresses automatic hook scope bias).
- No term-coverage tier: the sort key has no rank for how many query terms an item holds. Two such tiers (an idf-weighted count of held terms, all-terms-first) were compared blind with this order on a real query log; on queries of three or more terms this order was rated better (15 better, 2 worse, 12 tie; 8 better, 0 worse, 5 tie). Their only clear gain was in synthetic stores of many one-word items, where BM25 length weighting ranks a longer item that holds more of the query below them.

## Locks, deadlines, and hook budgets

- **Write lock wait** (`rust/src/store/connect.rs`): `PRAGMA busy_timeout` caps at `BUSY_TIMEOUT_MS = 5000`, while `BEGIN IMMEDIATE` and migrations loop in `LOCK_WAIT_SLICE_MS = 100` wall-clock slices up to `WRITE_LOCK_WAIT_S = 15.0` (avoiding SQLite sleep-counter drift under load).
- **Prompt hook budget** (`rust/src/service/recall.rs`): End-to-end execution is bounded by `HOOK_BUDGET_S = 12.0` (safely inside the `15` second harness timeout configured by `sm hooks print`). If `claude -p` errors, times out, or hits backoff (10 minutes after 3 consecutive failures, where a failure less than `FAILURE_DEDUPE_S = 5.0` seconds after the last counted one does not count, automatically invalidated when `claude_bin`, `model`, or `timeout` changes), `sm hook prompt` shows the local search's hits over an idf floor instead.
- **Prompt hook recall** (`rust/src/service/recall.rs`): `run_local_query` (`rust/src/service/query.rs`) searches with the prompt's rarest held words (accented words, built-in English stopwords and `[prompt_hook] extra_stopwords` left out). For a prompt of `PICK_MIN_WORDS = 8` or more words it runs with no floor, and `claude -p` gets one call to pick from up to `PICK_NOTES = 12` hits the session has not seen (the search pool ends at `FTS_CANDIDATE_LIMIT = 50` rows, or `BIASED_CANDIDATE_LIMIT = 100` with a bias), with secrets cut from the prompt and the notes: it answers with `number:score` pairs, and only the numbers are used, so text in a prompt or note can change which of the 12 notes show and nothing else. An answer that is no pick list shows nothing. When the owner's text holds an accented word (pasted blocks left out), the same call answers two lines (`WORDS_RULES`, with the `[prompt_hook.projects]` table): 3 to 10 English search words, then the pairs. The words run through `run_local_query` with the strict `local_min_idf` floor, and up to `limit` notes show in this order: scored 2, found by the words, scored 1. The words also set the hint's query and add the scopes of the project codes they name, so for these prompts text in a prompt or note can also change what that second search looks for. A missing, `NONE` or over-long (`MAX_QUERY_WORDS = 12`) words line leaves the picks alone. The call is made even with no candidate. For a shorter prompt, `model = "none"`, a failed call or backoff, `[prompt_hook] local_min_idf` is the floor once the scope has at least `20` active items: left out of config.toml, it is `LOCAL_TAU = 8.0` capped at `2 · ln(items in scope)` (`LOCAL_TAU_RARE_WORDS`), so two words found in one item each always clear it; a value that is set is used as set (`0.0` disables). In `hook.log`, `path` is `haiku` (picked, or nothing to pick from, with `rewrite_ms` 0), `none` (the model picked nothing), `local` (with its cause in `fallback`: `short`, `off`, `backoff`, `timeout` or `error`) or `error` (the first search hit a lock or the deadline, or the answer was no pick list); `rewrite_ms` is the model call. Each injected line holds the item's evidence `tag`. The search unions matching `[scopes]` matchers additively with the `cwd` repo via `matching_scope_paths` whenever the prompt names a configured `[prompt_hook.projects]` code mapped in `[scopes]`, and attaches those paths as automatic `scope:<path>` soft biases (`+0.3` via `BIAS_BOOST`) unless `[query] default_bias = ["relevance"]` is configured.
- **No long transactions across I/O**: Model calls in `rust/src/service/capture.rs` and file scans in `rust/src/service/import_.rs` finish before opening short SQLite transactions.

## Code layout and layer rules

```text
rust/
├── migrations/
│   ├── 0001_init.sql            SQLite tables, FTS5 indexes, triggers
│   ├── 0002_indexes.sql         B-tree indexes on (status, repo), source, partial superseded_by
│   ├── 0003_dedupe_per_file.sql items_dedupe also keys task log and handoff items, amended or not, by source
│   └── 0004_items_raw_external_content.sql items_raw indexes items in place instead of keeping its own copy
├── src/
│   ├── core/                    pure domain logic: fold, refs, terms (stands_as_word), rank, tags, item, redact, dedup; json (serde_json with Python's spacing and float repr), text and path helpers
│   ├── store/                   all SQLite queries: connect, items, search, related, stats, transfer, upkeep
│   ├── sources/                 parsers: tasklog, handoff, automemory, transcript, agy, proposal, turns (test-only)
│   ├── service/                 command orchestration: put, query, list, show, related, supersede, retire, amend, recall, capture, catchup, import_, upkeep, doctor, stats, transfer, backup, setup, usage, mcp
│   ├── cli/                     parser (args.rs), formatting, process entrypoint
│   ├── clock.rs                 SM_UTC_OFFSET and thread-safe OS localtime_r formatting
│   └── config.rs                defaults, TOML merge/comment serializer, [scopes], repo resolution
└── tests/                       unit + CLI integration tests + fixtures/
npm/
├── simple-memory/               Node 18+ launcher (bin/sm.js), target resolver (lib/platform.js), install method (lib/install-method.js), update check (lib/update.js, scripts/check-update.js), postinstall fallback
├── platforms/<os>-<arch>/       optional-dependency native binary packages (darwin-arm64, darwin-x64, linux-*)
└── test/                        wrapper, update check, postinstall, and staging tests (npm_wrapper.test.mjs)
```

Dependencies flow downward (`cli` -> `service` -> `store`/`sources`/`config` -> `core`; all layers may use `clock`, `error`) with three small helper exceptions (`rust/src/config.rs` -> `service::capture`, `rust/src/config.rs` -> `service::query::LOCAL_TAU`, `rust/src/config.rs` -> `sources::iterate`); `stands_as_word` lives in `rust/src/core/terms.rs` so `rust/src/store/connect.rs` (`sm_word`) and `rust/src/service/recall.rs` both call into `core`. Explicit `#[cfg(test)]` gates keep test helpers out of release binaries.

The npm wrapper (`npm/simple-memory/bin/sm.js`) sets `SM_INSTALL_METHOD` in the child environment to `pnpm` when the package's real path is in a pnpm store (`lib/install-method.js`) and to `npm` otherwise, so `sm update` runs `pnpm add -g` or `npm install -g` to match the install, forwards stdout directly (`stdio: "inherit"`), and after a normal child exit (`!signal`) calls `npm/simple-memory/lib/update.js` (`maybeNotifyAndRefresh`). On interactive TTY stderr (skipping non-TTY streams, `CI`, `SM_NO_UPDATE_CHECK=1`, `mcp`, `hook`, `hooks`, `update`, `--format json`, `--version`/`-v`, and `--help`/`-h`), it reads `$SIMPLE_MEMORY_HOME/update-check.json` (fallback `~/.simple-memory/update-check.json`), writes a one-line notice to stderr when a newer `major.minor.patch` version is cached, and spawns detached `unref()`'d `npm/simple-memory/scripts/check-update.js` whenever the cache is missing or at least 24 hours old (3-second timeout, atomic temp-file rename write, silent exit 0 on any network or filesystem error).

## Verification suite

- `scripts/dead_code_scan.sh rust`: Rewrites crate visibility in a scratch copy and compiles with `--force-warn dead_code` so release builds ship zero unreachable code.
- `scripts/smoke.sh`: Exercises `init`, `put`, `query`, `show`, `doctor`, `import catch-up`, `hook prompt`, and `backup` in an isolated scratch home with no external `claude` CLI on `PATH`.
- `scripts/test_scripts.sh`, `node --test npm/test/npm_wrapper.test.mjs`, & `.github/workflows/rust.yml`: Verifies shell scripts, npm wrapper behavior, and Rust suites across Linux (`ubuntu-latest`) and macOS (`macos-latest`).

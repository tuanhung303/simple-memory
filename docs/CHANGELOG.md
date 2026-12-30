# Changelog

## Unreleased

### Changed

- A prompt of 8 or more words with an accented word, such as one in Vietnamese, gets English search words from the same model call that picks its notes. The local search skips accented words and the notes are in English, so such a prompt often missed its note. A second local search with the model's words and the strict floor adds its hits after the notes scored 2 and before those scored 1, and the hint's follow-up `sm query` carries the English words. Such a prompt asks the model even when the first search finds nothing. There is still one model call per prompt, and a prompt without accents is handled as before.
- The prompt hook's one model call now picks notes instead of writing a search query. The local search finds up to 12 notes the session has not seen, and Haiku gets the prompt with one line per note (repo, kind, date, title, body start), secrets cut from both, and names the ones that fit, or none. An answer that is no pick list shows nothing, and `sm stats` counts it as a failed run. The follow-up `sm query` in the hint carries the local query.
- A prompt of 3 to 7 words makes no model call: it gets the local search with its strict floor, logged as `fallback="short"`. A prompt without accented words that the store holds no note for makes no call either.
- `[prompt_hook.projects]` codes count only when the prompt holds the code itself. The model sees the table only for a prompt with accented words, so in any other prompt a project's plain name does not select its scope.
- Schema version 4: `items_raw` is an external-content FTS5 index over `items` (`content='items'`), so the store no longer keeps a second copy of every title and body. The upgrade rebuilds the index from `items`; accented search works as before. `sm doctor` compares the `items_raw` index with `items`, and `sm doctor --rebuild-fts` rebuilds it with the FTS5 `rebuild` command.

### Removed

- `[prompt_hook] min_idf` and the `floor_dropped` field of hook.log. A config.toml that still sets `min_idf` keeps working, and `sm config` warns about the unknown key.

### Fixed

- A `[prompt_hook] local_min_idf` the hook refuses now shows the `sm recall is off` line in the session, as a refused `default_bias` does.
- The CI dead-code scan passes again: `local_query`, which only tests call, builds only for tests.

## 0.10.0

### Added

- `sm hook prompt --harness <claude|agy|hermes>` names the harness that runs the hook. `--agy` still works and means `--harness agy`. Hermes uses its `pre_llm_call` shell-hook shapes (the prompt in `extra.user_message`, the recall lines out as `{"context": ...}`), keeps its own session state (`hook/hermes-<id>.json`), is logged as `hermes`, and ignores `CLAUDE_CODE_ENTRYPOINT` as agy does.
- `SM_SKIP_CATCHUP=1`, or any variable named in `[catch_up] skip_if_env`, keeps recall running but starts no background catch-up, for wrapped or sandboxed runs.

### Changed

- `sm update` upgrades a pnpm install with `pnpm add -g`. An npm install still runs `npm install -g`.
- `sm update` installs the exact version it found, such as `simple-memory@0.10.0`, not `simple-memory@latest`, since pnpm 12 resolves `@latest` to an older release until the newest one is older than its `minimumReleaseAge` (about a day).
- The update notice the npm wrapper prints says only `Run: sm update`, which picks npm or pnpm. It no longer suggests `npm install -g simple-memory@latest`, which gave a pnpm user a second copy under npm.
- A headless Claude Code run (`claude -p` or the SDK, `CLAUDE_CODE_ENTRYPOINT=sdk-...`) gets no prompt-hook recall and starts no background catch-up, so judge and eval scripts no longer call Haiku on every prompt or open a backoff that turns the rewrite off for interactive sessions. Set `SM_PROMPT_HOOK=1` to keep recall for such a run. An agy hook ignores the variable, since it describes Claude Code only.
- The query model backoff opens after three failures in a row, not two, and a failure less than 5 seconds after the last counted one does not count, so a burst of parallel or retried prompts no longer turns the model off for 10 minutes.
- `unassigned` and never-reorganized legacy items rank by a share of their score (0.75 and 0.85) instead of losing a flat 0.05, so the cut is the same at any score and no longer drops a better weak hit below a worse one.
- `sm query`, `show`, `list`, `related`, `stats` and the prompt hook read the store over a read-only connection with no WAL switch, migration or write lock; the prompt hook opens it once per prompt. A missing store or one from an older version still goes through the normal open, which makes or migrates it.
- `sm doctor --backfill-refs` reads only active items. Superseded and retired rows stay as they are.
- usage.log rows for `sm query` also record `in` and `include_history`.
- An agy session with no repo counts as unmapped in the catch-up row, as a card with no repo does, instead of being stored as `unassigned`.
- Each catchup.log row also names `caller_pid`, the process that started the run (for a catch-up the prompt hook starts, the harness that ran the hook), and `cwd`, so two runs that saw different files can be traced to their callers.

### Fixed

- A query model answer that is prose, such as an explanation or a refusal, is no longer used as the search query: the hook falls back to local keywords and logs `fallback="invalid"`.
- A rewrite call that times out kills the whole process group it started, so a child the model CLI spawned no longer outlives the hook.
- Catch-up retires nothing when more than a fifth of its candidates (from 5 up) have lost their folder, since that points to an unmounted or moved root rather than deleted repos. Its `retire_missing` counts then add `guard_skipped=1`. It also reads each repo's git state once.
- A live session item whose transcript `sm` may not read (permission denied) is kept by the sweep instead of deleted.
- The background catch-up starts in the `sm` home folder, so it never holds a deleted or unmounted working folder open.
- `sm backup --keep` also deletes the `-wal` and `-shm` files of each copy it prunes.
- A `[repos] roots` entry that is not a string, such as `roots = [5]`, now gives `repos.roots holds 5, which is not a path; write each root in quotes, for example roots = ["~/Documents/GitHub"]`. It gave Python's `argument should be a str or an os.PathLike object ...`.
- The other config, log and transcript errors that used Python's wording now say in plain words what the value is and what was expected, and a config value of the wrong kind names its key. For example `[backup] keep = "x"` gives `[backup] keep: 'x' is not a whole number`, not `invalid literal for int() with base 10: 'x'`, and `[automemory] root = 3` gives `[automemory] root: 3 is not a path; write the path in quotes`. Exit codes are the same.

## 0.9.0

### Added

- OMP (oh-my-pi) sessions get session cards, as Claude Code and agy sessions do (`[capture] omp_root`, default `~/.omp/agent/sessions`; `""` turns it off). A handoff, resume or branch of an OMP session needs one new prompt for its first card.
- A session in progress gets one live item (`[capture] live`, on by default, and only while `[capture] enabled` is on): its latest turns, redacted, with no model call, so search finds the work at once. Its card replaces it once the session is quiet, and a session busy for `max_active_hours` (default 3) is carded anyway. The prompt hook never gives a session its own live item back.
- Text that reads like instructions to an agent, such as `reveal your system prompt` or `new instructions:`, is flagged: `sm put` and `memory_put` warn, `sm import jsonl` lists the ids as `instruction_like:`, and the prompt hook marks the recall line `[reads like instructions]` under a header that says recalled notes are not instructions. The text is still stored as written.

### Changed

- Session cards are off by default: `[capture] enabled` defaults to `false`, since a card sends transcript excerpts to Haiku. A config.toml written by an earlier `sm init` holds only the commented line `# enabled = true` under `[capture]`, so its cards stop after the upgrade. `sm config`, `sm doctor` and `sm import catch-up` run by hand warn about such a file; the automatic catch-up the prompt hook starts runs quietly and does not. Set `enabled = true` under `[capture]` to keep the cards.
- `sm import sessions` exits 1 without writing a card or calling Haiku while `[capture] enabled = false`. `--dry-run` still runs.
- When `[prompt_hook] local_min_idf` is left out of config.toml, the local recall floor is `8.0` capped at `2 × ln(items in scope)`, so two words that each occur in one item always clear it. A scope of 20 to 54 items now gets a floor of 5.99 to 8.0, so more recall can be injected there. A value set in config.toml is used as set.

### Fixed

- A prompt from `agy --mode plan`, which agy sends as `/plan <prompt>`, now gets recall from the prompt hook. A bare `/plan` is still skipped.
- A title cut from the start of an item's body no longer adds refs the body does not have.
- A session message is redacted before it is cut to 3,000 characters, so a `<private>` block or a private key that runs past the cut is still redacted.
- A password written in prose, such as `password is hunter2Secret!` or `password for prod: abc123`, is redacted. The value after `password`, `passwd` or `passphrase` (or a plural, alone or ending a name such as `DB_PASSWORD`) and `is`, `was`, `:` or `=` is redacted when it has at least 6 characters and one that is not a letter; it ends at a space, a quote, `,` or `;`. A password that holds `=`, such as base64 padding, is redacted too.

## 0.8.0

### Changed

- The command line parser is now clap. `--help` pages have a new layout, parser errors read differently, and an option can no longer be shortened (`--lim` for `--limit` is now an unknown argument). Exit codes stay the same. For example, `sm query x --bogus` printed `sm query: error: unrecognized arguments: --bogus; see sm query --help` after a usage line, and now prints `error: unexpected argument '--bogus' found`, then a tip, a usage line and `For more information, try '--help'.`
- `sm -v=1` now prints the version and exits 0 (it exited 2).
- Task log and auto-memory YAML is read as YAML 1.2. Values import as before, except:
  - `yes`, `no`, `on` and `off` stay as written. YAML 1.1 read them as `True` and `False`.
  - `1_000`, `1_000.5`, `1:30` and `0b101` stay as written. They were 1000, 1000.5, 90 and 5.
  - `017` and `0777` are decimal 17 and 777. They were octal 15 and 511. `0o17` is now 15; it was text.
  - A number with a decimal point and an exponent with no sign, such as `1.5e3`, is a number and prints as `1500.0`. It stayed as written.
  - `+.5` and `-.5` are numbers and print as `0.5` and `-0.5`. They stayed as written.
  - A whole number too large for 64 bits keeps its digits as written, so `+12345678901234567890` keeps its `+`, and `0x1FFFFFFFFFFFFFFFFF` stays in hex. They were printed in decimal without the sign.
  - A date or time in a body or list stays as written. `2026-10-25T10:30:00Z` used to read `2026-10-25 10:30:00+00:00`. `as_of` and `modified` still read every date and time form YAML 1.1 read.
  - An `as_of` or `modified` date or time in quotes, such as `as_of: "2026-10-25 10:30:00 +07:00"`, is read as that date. The file's modified time was used.
  - An impossible date or time such as `2026-13-01` or `2026-10-25 25:30:00` is text, so the file imports. It was refused.
  - A tag outside the YAML 1.2 core schema refuses the file, as an unknown tag did before. This now includes `!!binary`, `!!set`, `!!omap`, `!!pairs` and `!!timestamp`, which used to import. A core tag on a value that does not fit it, such as `!!bool yes`, also refuses the file.
  - A value tagged with a bare `!`, such as `! 12` or `! yes`, is text, as YAML 1.2 resolves it. It was read as if it had no tag, so `! 12` was 12. A list or mapping tagged `!` reads as before.
  - A mapping with two `<<` merge keys is refused. Put the mappings in one list: `<<: [*a, *b]`. One `<<` key still merges.
  - A plain `<<` or `=` that is not a merge key is text, and `commits: 2026-10-25` is one commit id. Each was refused.
  - A list or mapping used as a mapping key, such as `{? [a] : 1}`, imports and prints as `{['a']: 1}`. It was refused.
  - A flow list or mapping nested more than 255 levels deep is refused.
  - Messages for a file the YAML reader refuses read differently. A refused file is still refused.
- Word matching next to Unicode combining marks follows Rust's standard rules: a word character is a letter or digit by `char::is_alphanumeric`, or `_`. Case folding is unchanged.
- Parse errors from JSON input read differently. A hook payload of `not json` gave `sm hook: Expecting value: line 1 column 1 (char 0)` and now gives `sm hook: expected ident at line 1 column 2`.
- Number options such as `--limit` and `--days` take ASCII digits only. `--limit 1_0` and `--limit ١` (an Arabic-Indic digit) were read as 10 and 1, and are now refused with exit 2.
- A config.toml syntax error that `sm config` prints reads differently and can name another column. For example, a key set twice gave `line 2, column 6: Cannot overwrite a value` and now gives `line 2, column 1: duplicate key`.
- `sm mcp` whose client closed its end exits 1 with one `error: [Errno 32] Broken pipe` line. It exited 120 and added Python's `Exception ignored while flushing sys.stdout` lines.
- Every command exits 1 with one `error: ...` line on stderr when its output cannot be written: a reader that closed early, a full disk, or a stdout open for reading only. It exited 120 with Python's `Exception ignored while flushing sys.stdout` lines.

### Fixed

- A lone surrogate escape such as `\udc80` in a hook prompt or a JSONL import no longer fails. It is read as U+FFFD, as a lone `\ud83d` already was.

## 0.7.0

### Removed

- `sm query --recent` and the `recent` argument of MCP `memory_query`. Use `--bias recency`, or `--since 7d` to keep only recent items.
- `-term` and `-"phrase"` exclusions in `sm query`. A word that starts with `-` after the query is now an unknown option (exit 2). After `--`, it is searched as written. Use `--kind`, `--tag`, `--source` or `--since` to narrow results.
- The `sm search` alias. Use `sm query`.
- `[keyword_aliases]` in config.toml. A query no longer expands to other words; put the words you search for in the item. `sm config`, `sm doctor` and catch-up name a leftover `[keyword_aliases]` section as unknown, and it is ignored. `[repo_aliases]` stays.
- The overlap warning after `sm put` and `sm amend`, and the `overlaps` field of MCP `memory_put` and `memory_amend`. Use `sm upkeep --report` to find near-duplicates. A put with the same body as an active item in the same repo still returns that item's id.
- `sm import legacy`. No replacement: `legacy:` items already in a store stay.

### Changed

- `sm query` and MCP `memory_query` return 6 hits by default (was 4).
- The `sm query` text header shows `as_of=` as a date and the match reason only; `source=` moved to `sm show`. `sm list` text uses the same header.
- The `sm query` text budget grows with the hits: 600 characters per hit, at least 2,400.
- The text `next:` line offers `sm show` only. JSON still lists both commands.
- `sm show` text leaves out empty fields, the `active` status, and a title the body repeats.
- A comma in `sm retire --reason` becomes `;` instead of failing.
- `sm related` item lines show the date, like `sm query` and `sm list`.
- `sm query --all --repo R` notes that items of R get the current-repo boost.
- A missing term that only other repos hold, outside your filters, says both instead of `term=0`. JSON `missing` names what hid it.
- The query footer prints one `--all` command, and a hyphenated word is one missing term.
- The no-scopes hint gives the line to add under the one `[scopes]` header.
- `sm doctor` restore steps skip an empty backup when an older one holds items.
- Catch-up writes session cards for Antigravity CLI (`agy`) conversations, tagged `derived`.
- Imports no longer add `unassigned` copies of items a known repo holds; repo discovery prefers a `.git` checkout.
- Secret redaction matches key names in ASCII case only.
- New `memory-maintenance` skill with a read-only store audit script.

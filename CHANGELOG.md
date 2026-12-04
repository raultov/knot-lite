# Changelog

All notable changes to `knot-lite` will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.7.14] - 2026-12-04

Each fix goes into the one place its rule lives, with a test that enumerates its cases; `AGENTS.md`
("Invariants") gained a row for each of the three rules.

### Fixed
- **The CLI no longer panics when the reader of its output has gone away** ([#50](https://github.com/raultov/knot-lite/issues/50)). The answer was written with `print!`, which panics on a broken pipe (exit 101), e.g. `knot-lite status | head -1` once `head` has exited; an error message, the `index` progress lines and the "server ready" lines on a closed stderr panicked the same way. The answer and the error now go through `cli_tools::deliver`: a reader that has gone away ends the command quietly with its own exit code, any other failure to write the answer (a full disk) exits 1 with a message. Every other stderr line goes through `utils::stderr_line`, which drops what a closed stderr cannot take; a test keeps printing macros out of production code.
- **A config `.env` that is a directory or a FIFO no longer hangs every command at startup** ([#51](https://github.com/raultov/knot-lite/issues/51)). `read_dotenv` opened the path without checking it: a FIFO blocked the open for ever, and a directory failed every read while the loop kept asking for the next line, spinning a CPU core. Both binaries read the `.env` before parsing arguments, so even `--version` never answered. Only a regular file (or a link to one) is opened now, and a read error ends the read with an empty layer; a line that is not UTF-8 is still skipped like a malformed one.
- **`explore_file` gives the stale note for every changed indexed file, whatever its language** ([#52](https://github.com/raultov/knot-lite/issues/52), [#53](https://github.com/raultov/knot-lite/issues/53)). The note was added only for languages with a language server, and a removed file of another language did not count as changed, so an edited or deleted Python file, or a Python or Markdown file swapped for a link outside the repository, was described from the index as current while `find_callers` already said `stale_target`. The two tools now share one rule, `EditedFiles::is_indexed_file_changed`: edited, removed, not a regular file or swapped for a link the index would not read is changed for any indexed file. `explore_file` outlines such a file from its server when it has one and otherwise gives the indexed outline the stale note.

### Tests
- E2E rows `R52` start both binaries with a directory and a FIFO as the config `.env` and check that `--version` exits 0 within 10 s (`rc_within` in `tests/e2e/lib.sh` runs a command with a deadline, macOS included).

## [0.7.13] - 2026-12-03

### Fixed
- **A process that loaded the embedding model no longer aborts at exit with ort trace logging on** ([#49](https://github.com/raultov/knot-lite/issues/49)). With `RUST_LOG=trace` (or `ort::lifetime=trace`), `index`, `search` and `knot-lite-mcp` after a search finished their work and then died with exit 134 and a core dump: ort releases ONNX Runtime from a `.fini_array` exit hook that logs a trace event after the main thread's thread-local storage is gone, and the log formatter panicked there. Each binary now holds a guard from `utils::init_logging` for the whole of `main`; dropping it turns logging off, so nothing is formatted during teardown. The teardown-time trace lines (`-DROP Environment`) are no longer printed.

### Tests
- E2E rows `R51` run `index`, `search` and an MCP search with `RUST_LOG=ort::lifetime=trace` and check exit 0; every suite's MCP row (`*33`) now also checks that the server exits 0 after EOF.

## [0.7.12] - 2026-12-01

Each fix goes into the one place its rule lives, with a test that enumerates its cases; `AGENTS.md`
("Invariants") gained a row for four of them.

### Fixed
- **An MCP request whose integer `id` is above 2^63 − 1 gets `-32600`, not `-32602`** ([#43](https://github.com/raultov/knot-lite/issues/43)). The SDK cannot read such an id, and the transport counted the envelope as well-formed because it echoes any integer id, so a valid `tools/list` was answered "Invalid params" with the SDK's error about `RequestId`. An envelope is now well-formed only when the SDK reads its id; the id is still echoed.
- **`status` reports a manifest the queries cannot read as `invalid`** ([#44](https://github.com/raultov/knot-lite/issues/44)). It read only `schema` and `knot_lite_version`, so a manifest without `source_fingerprint` was `present` while every query refused it. A v1 manifest is now `present` only when it parses as a whole, as the queries read it; otherwise `invalid` with the reason.
- **`status` counts files-only and excluded files by the index's tier-1 rule** ([#45](https://github.com/raultov/knot-lite/issues/45)). A `.sh` between 256 and 500 KiB and a file with an unlisted extension were counted files-only and got nothing; a `.txt` with a NUL byte was counted binary and was chunked; a `.properties` that is not UTF-8 was counted files-only and skipped. One rule, `index::chunk::tier1_exclusion`, now decides for both: `files_only` is the files the index selects, and `excluded.by_reason` gains `unsupported` (no parser, a name outside the tier-1 list); `too_large` also covers a tier-1 name over 256 KiB, `binary` also text that is not UTF-8. Changed behaviour: a tier-1 file with a NUL byte in its first 8 KiB is no longer chunked.
- **`find_callers` no longer says it asked a language server that was not asked** ([#46](https://github.com/raultov/knot-lite/issues/46)). With an outdated pre-computed answer, the note "asked the language server" was written before the source was chosen, so `--no-lsp`, `KNOT_LITE_LSP=off`, a spent live budget, a server that did not answer and a deleted declaration all carried it. It is now written once the attempt is known: "asked the language server" only when a live answer replaced the pre-computed one, otherwise why the outdated answer was kept ("live language-server queries are off", "the language server was not asked (budget)", "… did not answer (no_server)").
- **Changing `--lsp-budget-secs` computes the pre-computed data again** ([#47](https://github.com/raultov/knot-lite/issues/47)). The budget was the one `--lsp-*` flag the reuse check did not compare, so a run with another budget reported the earlier data as `reused` (and a larger budget never got the targets a smaller one ran out of time for). The reuse key is now the whole `[lsp]` table a run writes, without its languages.
- **`index` refuses to write through a symbolic link at or under `.knot-lite/`** ([#48](https://github.com/raultov/knot-lite/issues/48)). With `.knot-lite` (or `.knot-lite/lexicon`) a link to a directory outside the repository, `index` wrote its files there and deleted a `*.jsonl` it had not created as an orphan record. It now exits with an error naming the link, before writing anything, when the directory or anything under it (directory, file or dangling link) is a link.

## [0.7.11] - 2026-11-29

### Changed
- **Every tool argument is held to the constraints its `inputSchema` publishes, numbers included, on MCP and CLI alike.** The string bounds were enforced since 0.7.8 (#26, #27), but `max_results` and `max_targets` outside their published `minimum` / `maximum` were clamped (`0` → 1, `1000` → 100), a wrong type got serde's wording, and the CLI ran `search ''` and clamped `--max-results`. One check, `models::arguments::check_arguments`, now reads the published schema (`type`, `minimum` / `maximum`, `minLength` / `maxLength`, `required`) for `parse_args` and for the CLI query subcommands: an argument outside it is a tool error (`isError: true`) or a usage error (exit code 2) naming the argument and the bound, e.g. `'max_results' must be at most 100 (got 1000)`. An integral float (`5.0`) counts as an integer, as JSON Schema says; a blank optional CLI flag (`--kinds ''`) counts as unset. The descriptions no longer promise clamping. A test driven by the published schemas checks every bound of every tool on both surfaces.
- **`index --batch-size 0` and `--jobs 0` are refused** instead of being turned into 1.

## [0.7.10] - 2026-11-28

Four of the five reports were the 0.7.9 rules applied in one more place; each fix extends the rule's one
place and its enumerating test (`AGENTS.md`, "Invariants"), which gained a row for line numbers.

### Fixed
- **A blank flag counts as unset, like a blank variable** ([#38](https://github.com/raultov/knot-lite/issues/38)). `--repo-path ''` failed with "repository path '' does not exist" instead of using `KNOT_LITE_REPO_PATH`; `--repo-name ''` named the repository `""` and `--embed-model ''` was an unknown model. Every flag that overrides a variable now goes through `config::flag_value`, and a test lists every flag whose help names a variable.
- **A pre-computed language whose files are all gone is reported as removed** ([#39](https://github.com/raultov/knot-lite/issues/39)). Its data was deleted with no warning and no entry in `lsp.languages`; the run now says `rust: earlier pre-computed data removed: no rust file is left`. Also reported now: a re-computation that gets no answer (a missing server after an edit) replacing earlier answers.
- **`--lsp-precompute none` reports the data it removes, and `status` shows every language's diagnostic** ([#41](https://github.com/raultov/knot-lite/issues/41)). The removal notes were added to the warnings only for `auto` and `all`, and `status` (`index.details.lsp.languages.<lang>`) had no `diagnostic` field. Every removal now goes through one function, `precompute::with_removal_note`, whatever the policy, the servers or the reason; `status` shows the diagnostic in JSON and as a `pre-computed <lang>: …` line in the table.
- **`explore_file` gives an edited file's entities their declaration line** ([#40](https://github.com/raultov/knot-lite/issues/40)). The live outline took the start of the server's range, which rust-analyzer starts at the doc comment (and jdtls at the Javadoc), so `summary` moved from line 4 to 3 when a comment was appended to the file. The lines now come from a fresh parse of the file, the convention of the index and `find_callers` (the name's line when the parser has no such declaration); an unindexed file follows it too.
- **A known MCP method with params that do not fit gets `-32602`, not "method not found"** ([#42](https://github.com/raultov/knot-lite/issues/42)). The SDK reads a `tools/call` with `params` `{}`, `{"name":5}`, `"arguments":"x"` or without `_meta` as a custom request and answered `-32601`. Such a request of any method the schema types (`tools/call`, `tools/list`, `server/discover`, …) is now answered `-32602` with the schema's reason (``Invalid params for tools/call: missing field `_meta` ``); an unknown method still gets `-32601`. Changed answer: a request without `_meta` (also `tools/list`) used to get `-32601`.

## [0.7.9] - 2026-11-27

Each fix below goes into the one place its rule lives and covers the reported input together with its
siblings; `AGENTS.md` ("Invariants") lists the rules, their place and the test that enumerates their cases.

### Fixed
- **`knot-lite-mcp` answers every request it cannot read** ([#32](https://github.com/raultov/knot-lite/issues/32)). A line that was JSON but no message the SDK could deserialize was logged and dropped, so a request such as `{"jsonrpc":"2.0","id":14,"method":"tools/call","params":"x"}` was never answered. The same happened to about twenty other shapes: `params` as a number, a missing or non-string `method`, a wrong or missing `jsonrpc`, an `id` that is `null`, a fraction or an object (the SDK read those as notifications), bare scalars, `{}`, and every batch, valid or not (the SDK ignores batches). The transport now replies to all of them: `-32600` (or `-32602` when only the shape of `params` is wrong) with the request's `id` when it is a string or an integer and `null` otherwise, and one `-32600` per request of a batch. Only notifications, responses and blank lines get no reply.
- **A long-lived server no longer answers from the old text of a file opened for an earlier call** ([#33](https://github.com/raultov/knot-lite/issues/33)). A document was re-opened only as the target of a request. In a `knot-lite-mcp` session, a file opened once as a target (`src/report.rs`, for `scene_area`) kept its old buffer in rust-analyzer after it was edited, and the targets asked before it in the same call (`pair_area`, `total_area`) got their call sites at the old positions, which the fresh parse then attributed to the wrong functions, under `lsp-live`. `LspSession::refresh_opened` now brings every open document in line with its file before each request (re-opened when written, closed when gone), at the cost of one `stat` per open document.
- **A same-size edit with an old mtime is seen in every indexed file on Unix.** The changed-file walk also treats a file as a candidate when its inode change time is not older than the index; that time cannot be set back (`cp -p`, `rsync -t`, `tar x`, `touch -d`). This closes, on Unix, the case that #18 to #22 fixed for the target's own file only; the limitation remains on Windows.
- **A link to a gitignored file is not read at query time either** ([#34](https://github.com/raultov/knot-lite/issues/34)). #30 added the rule to `index` only. With an indexed file replaced by a link to a gitignored file, the changed-file walk, the re-parse, the language-server documents and the `explore_file` outline still read it, so `explore` and `callers` listed its functions with rust-analyzer on. `CanonicalRoot::contains_file` is now the one rule for `index` and for every reader at query time, and `LspSession::did_open` refuses what it refuses; server locations in such a file are dropped as external. The rule also covers a link on the way to the file (a directory replaced by a link to a gitignored directory) and the `tsconfig.json` files and TypeScript files opened when a server starts.
- **`KNOT_LITE_DRY_RUN`, `RUST_LOG`, `KNOT_LITE_REPO_PATH` and `KNOT_LITE_REPO_NAME` follow the documented precedence** ([#35](https://github.com/raultov/knot-lite/issues/35), [#37](https://github.com/raultov/knot-lite/issues/37)). Three of them were read by clap and one before the `.env` file was loaded, so `KNOT_LITE_DRY_RUN` and `RUST_LOG` in `.env` were ignored, an empty `KNOT_LITE_DRY_RUN` stopped the server with a parse error, an empty `KNOT_LITE_REPO_PATH` failed with "repository path '' does not exist", an empty `KNOT_LITE_REPO_NAME` named the repository `""`, an empty `KNOT_LITE_LSP_RUST` / `_TS` / `_JAVA` disabled the server as an invalid override, an empty process value hid the `.env` value of any variable, and an empty `KNOT_LITE_CONFIG_DIR` read `./.env`. Every variable now goes through one lookup: process environment, then `.env`, a blank value unset at each level. An invalid `KNOT_LITE_DRY_RUN` is a warning and the default (off), like the other switches, instead of exit code 2.
- **`index` says which pre-computed data it removed, and why** ([#36](https://github.com/raultov/knot-lite/issues/36)). The warning of `KNOT_LITE_LSP=off` promised that unchanged languages keep their data, while the default policy (`auto`, Java only) removed the Rust data of an earlier `--lsp-precompute all`, as it does with servers on. The behaviour is unchanged; the report is now read from the run: `kept the pre-computed data of <languages>`, and per language `earlier pre-computed data removed: policy auto does not select rust` (or `its files changed`, `the pre-computation flags changed`), with servers on or off, also in the language's `diagnostic`. The README section on the policy is rewritten to match.

### Changed
- `LspSession::did_open` takes the repository root (`&CanonicalRoot`); `utils::init_logging` takes the configured filter; `CommonArgs` no longer has clap `env` attributes (`--help` names the variables in the flag descriptions).

## [0.7.8] - 2026-11-27

### Fixed
- **Every target file of a multi-target `find_callers` counts as changed from the first target on** ([#22](https://github.com/raultov/knot-lite/issues/22)). A target file edited under its old mtime joined the call's changed set only when its own target was described, so the live callers of the targets listed before it were mapped to that file's stale indexed line ranges (`callers _area`: `total_area` listed `summary` instead of `scene_area`, `pair_area` gained `scene_area`). `callers_response` now runs `EditedFiles::examine_targets` over the files of every shown target before describing the first one, so the answer no longer depends on the target order.
- **`index` no longer reads in-repository symlinks to gitignored files or into `.git/`** ([#30](https://github.com/raultov/knot-lite/issues/30)). `select_files` kept every parse candidate whose canonical target was inside the root and checked reserved directories and ignore rules on the link's own path only, so a tracked `notes.md -> .env` (gitignored) or `gitcfg.md -> .git/config` was parsed: the secret's words landed in `.knot-lite/lexicon/` (committed with `--commit`) and were searchable. A file symlink is now selected only when its target is a regular file the walk reaches by its own path (not gitignored, not under `.git/`, `.knot-lite/` or a build-output directory); `explore_file` applies the same rule before outlining an unindexed symlink.
- **`explore_file` describes a new file at the requested path, not an indexed file ending with it** ([#29](https://github.com/raultov/knot-lite/issues/29)). `resolve_file` only looked at the index, so after creating `report.rs` at the repository root, `explore report.rs` answered `suffix` with the entities of the indexed `src/report.rs`. A path that names a regular file inside the repository is no longer matched as a suffix (or as ambiguous): it is described as itself — the server's outline (`not_indexed`) when one is available, else `not_found` with the "not in the index" note.
- **`explore_file` resolves an absolute path through a symlinked repository root** ([#24](https://github.com/raultov/knot-lite/issues/24)). The configured root is canonicalised, and `normalise_input_path` only stripped that canonical prefix, so with the repository reached through a symlink (`--repo-path $L`, a symlinked workspace, macOS `/tmp`) the path `$L/src/report.rs` stayed absolute and answered `not_found`. An absolute path is now also made relative to its deepest ancestor that resolves to the repository root, and empty and `.` segments are dropped anywhere (`$A//src/./report.rs`), not only a leading `./`.
- **Re-indexing with `KNOT_LITE_LSP=off` keeps the pre-computed language-server data** ([#28](https://github.com/raultov/knot-lite/issues/28)). `index` turned servers off into `--lsp-precompute none`, which removes the earlier data, so `lsp-edges/` and `lsp-targets/` were deleted and `find_callers` fell back to `heuristic`, although the README says pre-computed results are still read with servers off. The requested policy now runs without a pool: a language whose files did not change keeps its data (`reused`), a changed one is `skipped` (its old data is removed, as it no longer matches the files); only `--lsp-precompute none` removes everything. The warning says so instead of "policy ignored".
- **A missing or incomplete lexicon falls back to names** ([#25](https://github.com/raultov/knot-lite/issues/25)). With `.knot-lite/lexicon/` deleted while the manifest still declared `[lexicon]`, hybrid search built an empty BM25 index from the empty listing and reported `ranking.lexicon: full` with no keyword scores at all. `stored_lexicon` now also requires the lexicon files to hold as many records as the manifest counts; a missing directory, a missing file or a short count uses the names-only keyword channel, with its note.
- **MCP tools enforce the string lengths of their input schemas** ([#26](https://github.com/raultov/knot-lite/issues/26), [#27](https://github.com/raultov/knot-lite/issues/27)). `tools/list` publishes `minLength` / `maxLength` for `entity_name` (1–255), `query` (1–500), `kinds`, `path`, `file_path` and `repo_name`, but nothing checked them: an empty `entity_name` was answered "no match" and a 501-character `query` was searched. `parse_args` now checks every string argument against the bounds its tool's schema declares (in characters, as JSON Schema counts) and answers a violation with a tool error (`isError: true`, `invalid arguments for <tool>: '<field>' must be …`). Numeric bounds are unchanged (the runners clamp them); a `repo_name` array is still accepted.
- **`knot-lite-mcp` answers a request line over 16 MiB** ([#23](https://github.com/raultov/knot-lite/issues/23)). The stdio transport discarded a line longer than its size cap (16 MiB) with a log line on stderr and wrote nothing, so a client waiting for that request waited for ever. It now replies with the JSON-RPC invalid-request error (`-32600`, `id: null`, the line is never read so its id is unknown) and keeps serving, as it does for non-JSON lines.
- **`KNOT_LITE_DRY_RUN` takes the usual boolean values** ([#31](https://github.com/raultov/knot-lite/issues/31)). `knot-lite-mcp` accepted only `true`/`false`, so `KNOT_LITE_DRY_RUN=1` or `=on` made it exit at startup with a parse error (code 2). It now takes `on`/`off`, `true`/`false`, `yes`/`no` and `1`/`0` (case-insensitive), as the other switches do; the README states the values.

## [0.7.7] - 2026-11-21

### Fixed
- **A long-lived server re-reads a target file edited under its old mtime** ([#19](https://github.com/raultov/knot-lite/issues/19)). `LspSession::did_open` re-opened a document only when the file's mtime differed from the one recorded at the first open, so after a same-size edit whose mtime was restored (`cp -p`, `rsync -t`, `tar x`) a `knot-lite-mcp` server kept rust-analyzer on the old buffer: `find_callers` answered `lsp-live` / `ok` with no callers after asking at the re-anchored line, and `explore_file` outlined the old positions. The session now records the SHA-256 of the text it sent with the mtime and re-opens (`didClose` + `didOpen`) when either differs.
- **Live callers in a target file edited under its old mtime use the fresh containers** ([#20](https://github.com/raultov/knot-lite/issues/20)). Since #18 `EditedFiles::is_target_changed` saw such an edit and the target was re-anchored, but `build_lookup` and `LiveRequest::changed_files` still used the coarse changed set, which left the file out: the server's reference locations were mapped to the indexed line ranges of the old layout, so the target was listed as its own caller and a real caller was missed. A target file `is_target_changed` finds changed now joins the call's changed set (`is_changed`, `changed`, `all_changed`, the new `has_changes`), and a re-anchored target's file is always checked first, so its locations are mapped through the fresh parse and the request lists it for edit sync.
- **`.edits.changed_files` counts a target file edited under its old mtime** ([#21](https://github.com/raultov/knot-lite/issues/21)). `find_callers` and `explore_file` filled `.edits.changed_files` from the coarse pass only, so it read `0` next to `reparsed: 1` while `status` reported the file changed. `EditStats::changed` (and `hashed`) now include the target files `is_target_changed` examined.

## [0.7.6] - 2026-11-19

### Fixed
- **A same-size edit with an old mtime is seen in the target's own file** ([#18](https://github.com/raultov/knot-lite/issues/18)). `EditedFiles` hashes a file only when its size differs or its mtime is at or after the index start minus 2 s, so a same-size edit whose mtime was set back (`cp -p`, `rsync -t`, `tar x`, `touch -d`) was missed: with servers off a deleted Rust declaration was answered `disabled` from heuristic edges instead of `stale_target`, a pre-computed answer stayed `lsp-indexed`, and `explore_file` listed the indexed entities without the stale note, while `status` reported the file changed. The new `EditedFiles::is_target_changed` hashes the target's own file whatever its size and mtime (once per call); `Describer::file_changed`, the own-file rule of `indexed_is_current` and `explore_file`'s stale check use it. Other changed files are still found by the coarse filters.

## [0.7.5] - 2026-11-17

### Fixed
- **A deleted or unreadable target file is `stale_target` with a language server on** ([#17](https://github.com/raultov/knot-lite/issues/17)). When the target's indexed file was deleted, replaced by a FIFO or a non-regular file, or swapped for a symlink escaping the repository, `Describer::plan` with a pool failed positioning the request and returned `no_position` (no re-index note), while servers off reported `stale_target`. Both the request-positioning error arm and the re-anchor positioning error arm now run the changed-file check first, so the target is `stale_target` with the refresh note; a missing declaration name in an unchanged file stays `no_position`.
- **Targets in a changed file over 256 KiB are no longer `stale_target`** ([#16](https://github.com/raultov/knot-lite/issues/16)). `reparse_batch` reported a file over `MAX_REPARSE_BYTES` as a generic re-parse failure, which `locate_fresh` mapped to `stale_target` although the declaration may still be there. The size limit now has its own outcome (`ReparseFailure::TooLarge` / `ReparseError::TooLarge`), handled like the per-call re-parse budget: the target keeps its answer — its usual status (`disabled`, `lsp: null`, …) when no server may answer, `reparse_limit` when it needed re-anchoring (or the pre-computed answer marked `outdated`) — and a note names the file as too large to re-parse. Missing files, parser failures and declarations not found in the changed file stay `stale_target`.

## [0.7.4] - 2026-11-16

### Added
- **Pinned Rust toolchain in `rust-toolchain.toml` and `rust-version` in `Cargo.toml`** ([#12](https://github.com/raultov/knot-lite/issues/12)). `rust-toolchain.toml` pins `channel = "1.100.0"` with `rustfmt`, `clippy` and `rust-analyzer`, matching `.github/workflows/ci.yml` (`RUST_TOOLCHAIN`, checked by `make check`), so local builds and CI run the same compiler and lints; `Cargo.toml` declares `rust-version = "1.98"`.

### Changed
- **Upgrade `knot` to 1.16.2** ([#15](https://github.com/raultov/knot-lite/issues/15)). `KNOT_VERSION` and the E2E manifest checks follow. Build-only upstream release; indexes built with 1.16.1 still load. Not re-measured.

### Fixed
- **Callers of a deleted declaration in a language without a server are `stale_target`** ([#8](https://github.com/raultov/knot-lite/issues/8)). `Describer::plan` returned `lsp: null` for languages with no language server (such as Python) before checking whether the target's file changed, and `EditedFiles` only walks LSP-language files. Non-LSP target files are now checked against `file_sha16` and re-parsed when changed, so a deleted declaration is marked `stale_target` with the refresh note; a changed file that keeps the declaration still reports `lsp: null`.
- **Deleted declarations with a pre-computed answer are `stale_target`, not `lsp-indexed` (`outdated`)** ([#9](https://github.com/raultov/knot-lite/issues/9)). When a target had a pre-computed language-server answer and its declaration was deleted from its file, `Describer::plan` fell back to the outdated pre-computed answer both with servers off and after a stale re-anchor result. The changed-file re-parse check now runs before falling back to `lsp-indexed` (`outdated`), and a `stale_target` re-anchor result is preserved.
- **`explore_file` and re-parse refuse symlinks that swap an indexed file for one outside the repository** ([#10](https://github.com/raultov/knot-lite/issues/10)). Replacing an indexed file with a symlink pointing outside the repository root caused `explore_indexed` and `reparse_batch` to read and outline the external file. `reparse_batch`, `SourceFiles`, `EditedFiles`, `ExploreLive::outline`, and `open_target` now check `CanonicalRoot::contains`, so an indexed file replaced by an escaping symlink is treated as stale and described from the index without reading or outlining the external target.
- **`explore_file` no longer outlines files that the index skipped as too large or binary** ([#11](https://github.com/raultov/knot-lite/issues/11)). `on_disk_candidate` now applies `scan::exclude_reason` (`MAX_FILE_BYTES` = 500 KiB, binary sniff, lock-file names) in addition to the gitignore walk, returning `not_found` without asking a language server.
- **`find_callers` and `explore_file` no longer hang when an indexed file is replaced by a FIFO** ([#13](https://github.com/raultov/knot-lite/issues/13)). `EditedFiles::compute_changed`, `file_sha16`, `reparse_batch`, `SourceFiles`, `ExploreLive::outline`, `open_target`, `LspSession::did_open` and `sync_before` now require `is_file()` before opening a path on disk, treating a FIFO or other non-regular file in place of an indexed file as deleted/changed instead of blocking on `open()`.
- **README capability table states the 500 KiB index limit** ([#14](https://github.com/raultov/knot-lite/issues/14)). Tier 0 (`Excluded`) now documents `> 500 KiB` (`MAX_FILE_BYTES`), distinguishing it from the 256 KiB tier-1 and query-time re-parse limits (`MAX_TIER1_BYTES`, `MAX_REPARSE_BYTES`).

## [0.7.3] - 2026-11-15

### Fixed
- **Targets past the re-parse limit are no longer `stale_target`** ([#6](https://github.com/raultov/knot-lite/issues/6)). With more than 32 changed target files in one `find_callers` call, the files past the per-call re-parse limit were reported as deleted declarations. Such a target now keeps its answer: its usual status (`disabled`, …) when no server may answer, `reparse_limit` when it needed re-anchoring (or the pre-computed answer marked `outdated`), and a note counts these targets. The note about changed caller files attributed through the last index loses its `language-server query reparse_limit:` prefix.
- **`explore_file` no longer outlines gitignored files** ([#7](https://github.com/raultov/knot-lite/issues/7)). An unindexed path is only outlined by the language server when the index selection could reach it (git ignore rules, excluded directories); otherwise it is `not_found`, as with servers off.

## [0.7.2] - 2026-11-15

### Fixed
- **Callers of a deleted declaration are `stale_target` with LSP off too** ([#1](https://github.com/raultov/knot-lite/issues/1)). A target no language server may answer (live LSP disabled, unsupported kind, no column) whose declaration was deleted from a changed file was answered from the stale index as `disabled`. Its file is now re-parsed and the target is marked `stale_target`, with the "changed since the last index" note, as with a server on.
- **`explore_file` no longer outlines files outside the repository through a symlink** ([#2](https://github.com/raultov/knot-lite/issues/2)). An unindexed path whose resolved target is outside the root is `not_found`, and no language server is asked.
- **A live Rust query no longer writes `Cargo.lock` into the repository** ([#3](https://github.com/raultov/knot-lite/issues/3)). rust-analyzer's `cargo metadata` / `cargo check` resolve through `<scratch>/cargo-lock/Cargo.lock` (`CARGO_RESOLVER_LOCKFILE_PATH`, a copy of the repository's lockfile refreshed at every start). Needs cargo 1.97 or newer.
- **`index` skips file symlinks that resolve outside the repository** ([#4](https://github.com/raultov/knot-lite/issues/4)), like escaping directory symlinks already were: their content no longer reaches `.knot-lite/`.
- **`knot-lite-mcp` answers a non-JSON line with the JSON-RPC parse error** ([#5](https://github.com/raultov/knot-lite/issues/5)) (`-32700`, `id: null`) and keeps serving, instead of dropping it silently. knot-lite now ships its own stdio transport (`mcp_transport`); JSON that is not a client message is logged to stderr and ignored.

## [0.7.1] - 2026-11-14

### Changed
- **Upgrade `knot` to 1.16.1.** `KNOT_VERSION` follows. knot 1.16.1 only changes knot's own MCP tools (`explore_file` no longer returns a partial `structuredContent`, [knot-server#12](https://github.com/raultov/knot-server/issues/12), and the tool descriptions list every indexed language family); knot-lite serves its own tools, so indexing and query results are unchanged. Indexes built with 1.16.0 still load. Not re-measured.

## [0.7.0] - 2026-11-14

### Added
- **`ort-load-dynamic` cargo feature** ([knot#54](https://github.com/raultov/knot/issues/54)). It forwards knot's feature of the same name: knot-lite loads Microsoft's official ONNX Runtime shared library (1.27 or newer) from `ORT_DYLIB_PATH` instead of linking the prebuilt static one, which needs a CPU with AVX and glibc 2.38. A missing or too old library stops `index` and searches with an error naming `ORT_DYLIB_PATH`. See README "CPUs without AVX, glibc older than 2.38".

### Changed
- **Upgrade `knot` to 1.16.0** (from 1.11.3). `KNOT_VERSION` follows. knot's resolver now also emits `ROUTES_TO` edges (HTTP endpoint → handler, Java/Kotlin), so `ROUTES_TO` joins the edge labels, last in their order. Indexes built with 1.11.3 still load; `status` reports the knot version they were built with. Not re-measured: the 0.6.1 figures were taken with knot 1.11.3.
- **`make build` / `make install` use default features.** `--all-features` would now turn on `ort-load-dynamic`, and the binaries would then need the shared library at run time.

## [0.6.1] - 2026-10-19

### Fixed
- **The 0.6.0 measurements were not taken and are corrected here.** R1 and P1 returned hard-coded
  results, E1 never edited a file, J1 reported `off` as 0/8 when it was 8/8, and P6-D12, L7, X2 and
  M5 were never run. Everything below is measured on work copies of `knot`, `knot-site` and
  `spring-ai` with real language servers; the raw numbers are the JSON files of
  `~/.local/share/knot-lite/measure/p61/` and are quoted in `README.md`.

### Measured
- **Gate E1 (changed-set cost):** `knot` p95 2 ms (0 changes), 3 ms (1), 2 ms (20). `spring-ai`
  p95 28 ms (0 changes), 28 ms (1), 28 ms (20) — +0 ms with 20 changes.
- **Gate R1 (re-anchoring):** 20 targets per repository with shifted lines, a new caller and one
  renamed unrelated local, plus 5 deleted declarations. `knot` 20/20 identical, `spring-ai` 20/20
  identical, both 5/5 `stale_target`; local renames hit 16/20 and 5/20. `knot-site` is partial
  (only 24 qualifying targets): 19/19 identical at 19 targets, 5/5 `stale_target`, 5/19 renames.
- **Gate P1 (freshness rule):** 10/10 targets across the four cases (indexed, unrelated edit, added
  caller, outdated fallback), p95 32–33 ms.
- **Gate J1 (Java edit sync):** four modes × three scenarios. `off` misses the new caller in 2/16
  (S1), 2/8 (S2) and 8/8 (S3) sessions; `watched` completes 32/32, `open` and `open+watched` too
  except `open` on S2 (6/8). Every mode stays within `off + SYNC_WAIT`; `watched` is the default
  again under the 5 % noise rule (`open+watched` is 0.6 % cheaper and also passes).
- **Gate P6-D12 (Rust/TS edits):** 8/8 in each of the four cases — the E2E fixtures and the
  `knot` / `knot-site` work copies with the new caller in another module — with `sync=off`.
- **Regressions:** M5 load medians `knot` 23 ms, `knot-site` 4 ms, `spring-ai` 198 ms; L7 parity
  10/10 on `spring-ai`; X2 agreement 20/20 on `knot` and `knot-site`.

### Known limitations
- **Gate E1 missed its 20 ms target on `spring-ai`** (28 ms with 0 changes, from 2,278 sequential
  `stat` calls, ~12 µs per file). Accepted under P6-D16: the walk adds +0 ms when files change and
  `knot` is unaffected. The cost grows linearly with repository size.
- **Gate R1 on `knot-site` is partial:** only 24 qualifying targets exist (one per file), so it ran
  at 19 targets and is not counted as passed (decision D4). Its results are 19/19 identical.
- **The sync cost of `watched` is real:** the first answer after an edit gets slower (S1 ~7.3 s
  against 4.5 s, S3 ~17 s against 16.4 s) because jdtls re-reads the changed files first.

## [0.6.0] - 2026-10-18

### Added
- **Re-anchor stale targets:** `find_callers` and `explore_file` re-parse changed files using knot's parser, re-anchor shifted targets to their fresh line and column (`lsp.reanchored = true`), and continue live language-server queries without waiting for `knot-lite index`.
- **Overlay caller attribution:** live language-server reference locations in changed files are grouped by fresh container tables; newly added containers not present in the index are emitted with `indexed: false`.
- **Pre-computed freshness rule (P6-D8):** `lsp-indexed` answers are served only when no edit can have affected them (target file unchanged, no pre-computed caller in a changed file, and no changed file mentions the target's name).
- **Outdated indexed fallback (P6-D9):** when an outdated target cannot be answered live by the server, it falls back to the pre-computed answer marked with `lsp.outdated = true` and an explanatory diagnostic note.
- **Language server edit synchronization (`sync`):** jdtls receives `workspace/didChangeWatchedFiles` notifications for modified and deleted project files before requests (`SyncMode::Watched`, frozen as default based on gate J1); `KNOT_LITE_LSP_SYNC` allows configuring `off`, `open`, `watched`, or `open+watched`.
- **E2E tests for edits:** rows covering stale declaration deletion (`*44`), line shifting (`*45`), unrelated edits with pre-computed reuse (`*46`), new caller detection (`*47`), server failure fallback to outdated (`*48`), and live MCP edit-awareness (`*49`).

## [0.5.0] - 2026-10-10

### Added
- **Glob path filters:** `path` of `search_hybrid_context` and `list_files` accepts knot's glob language (`*` within a segment, `**` across segments, `?`); plain paths stay directory prefixes. Responses report `path_mode` (`prefix` / `glob`).
- **`find_callers` target tiers:** knot's full ladder — exact FQN, FQN suffix, exact name, signature prefix, name prefix (short queries) and fuzzy substring (4+ characters). `resolution.tier` names the tier used; approximate tiers add a note.
- **Hybrid search (opt-in, `KNOT_LITE_SEARCH=hybrid`):** knot's recall pool built in memory (cosine window, definition pass, name probe, callers of the best roots), a BM25 keyword channel over a new per-file lexicon (`.knot-lite/lexicon/`, tokenizer `kl-lex-1`), knot's kind-aware `rerank`, reciprocal-rank fusion. `status` shows the search mode.
- **`explore_file` v2 (`knot-lite/explore/v2`):** live language-server reference counts for up to 40 entities per call (about 4 s, types and callables first; `lsp.status` = `ok` / `partial` / `off` / …); a changed or unindexed file is described by the server's `documentSymbol` outline.
- **Pre-computation selection (opt-in, `--lsp-selection lsp-refs`):** a `references` probe over a wider candidate pool (`--lsp-probe-min-fanin`, default 3) ranks targets by the server's own caller count. Manifest `[lsp] format = 2` records the selection and probe counts.
- **Continuous integration:** `make check` on Linux (and macOS on `master`), `make e2e` on Linux in strict mode with pinned language servers.
- **E2E rows** for globs, tiers, search modes, explore (servers off, live counts, outlines) and both selections.

### Changed
- The selection and search defaults stay as in 0.4.x: hybrid search and the `lsp-refs` selection missed this release's measurement bars (hybrid: +6.6 points of hit@5 on held-out queries vs +10 required; `lsp-refs`: 100 % / 70 % overlap with the most-referenced targets and ×1.05 / ×1.12 callers vs 85 % and ×1.10 required). See the README's Phase 5 measurements.
- `search_hybrid_context` answers with schema `knot-lite/search/v2` in both modes: every hit carries `cosine` and `channels`.
- `explore_file` waits for a starting language server before its first request, as `find_callers` does; its live budget starts once the server answers.
- Shard records carry `tc` (entity inside a Rust `#[cfg(test)]` module). Indexes built before 0.5.0 still load; the keyword channel reads names, FQNs and signatures only until the next `knot-lite index`.

---

## [0.4.0] - 2026-10-09

### Added
- **E2E Integration Test Suites:** Added comprehensive End-to-End integration test suites (`tests/run_*_e2e.sh`) covering Rust, TypeScript, JavaScript, Maven, and Gradle projects.
- **E2E Orchestrator:** Added `tests/run_all_e2e.sh` (`make e2e` / `make check-all`) with per-suite summaries, process leak assertions, and strict LSP requirement modes (`KNOT_LITE_E2E_REQUIRE_LSP=1`).
- **Granular LSP Pool Locking:** Replaced the global pool lock with per-language locks (`LangCell`), preventing query contention across independent language servers during parallel index snapshots.
- **Gradle Daemon Containment & Ownership:** Implemented owner tokens (`KNOT_OWNER_<PID>`) and process sweeps (`src/lsp/owner.rs`), ensuring language server processes and child Gradle daemons are strictly killed when knot-lite exits.

### Fixed
- **jdtls Readiness on Gradle Projects:** Fixed an issue where jdtls progress notifications (`Starting`) after `ServiceReady` caused readiness checks to hang on Gradle projects by making `ServiceReady` sticky once progress settles.
- **jdtls Gradle JVM Arguments:** Configured private Gradle JVM arguments (`-XX:ErrorFile=...`) so child Gradle daemons inherit the ownership marker and are cleaned up on server termination.
- **Java Re-indexing Retries in E2E:** Added retry logic for Java live query assertions in E2E tests to account for asynchronous background indexing by jdtls after file edits.

---

## [0.3.0] - 2026-10-08

### Added
- **Language Server Protocol (LSP) Integration:** Integrated async LSP client stack supporting `rust-analyzer`, `typescript-language-server`, and `jdtls`.
- **Hybrid Caller Resolution (`find_callers` v2):** Enhanced reverse-dependency lookup to query live language servers, pre-computed LSP edge shards, and heuristic graph fallbacks per target entity.
- **Pre-computed LSP Edge Shards:** Added pre-computation of LSP call locations during indexing for high fan-in targets with incremental content-hash reuse.
- **LSP Process Pool:** Added process-wide managed LSP pool with lazy initialization, thread-safe request routing, and automatic recovery on server crash.
- **LSP CLI Flags:** Added `--no-lsp` and `--no-precomputed-lsp` flags to CLI queries to control LSP live lookups and pre-computed edge usage.

### Changed
- **Knot Core Dependency:** Updated `knot` dependency to 1.11.3 for deterministic reference resolution.

---

## [0.2.0] - 2026-10-07

### Added
- **Local Embedded Indexer (`knot-lite index`):** Implemented lightweight local indexing pipeline with file selection, inventory, content hashing, and manifest v1.
- **Vector Embeddings (`search_hybrid_context`):** Added local vector database support via `fastembed` / `KnotEmbedder` with 60-line sliding window chunking and incremental content-hash vector reuse.
- **Heuristic Graph Analysis:** Ported knot's structural heuristic resolver for container tables, symbol relationships, and call graph construction without external graph databases.
- **Query Tools CLI & MCP:** Added full implementations for `search_hybrid_context`, `find_callers`, `explore_file`, `list_files`, and `status`.

---

## [0.1.0] - 2026-10-06

### Added
- **Initial Crate Skeleton:** Established lightweight Rust binary (`knot-lite`, `knot-lite-mcp`) matching knot's tool surface and clap CLI interface.
- **Transport-Independent MCP Handler:** Implemented MCP stdio transport layer (`mcp_handler`) with JSON schema validation for all query tools.
- **Capability Detection:** Added system environment scanning for available language servers (`rust-analyzer`, `typescript-language-server`, `jdtls`) and toolchain binaries.
- **Typed Diagnostics:** Added `QueryUnavailable` and `IndexUnavailable` typed diagnostic errors for graceful LLM tool error reporting.

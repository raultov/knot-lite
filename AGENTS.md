# AGENTS.md — conventions for knot-lite

Rules for autonomous agents working in this repository. Phase plans (`docs/PLAN_*.md`, gitignored)
are local-only working documents provided by the human; they are never committed and may be
absent in a fresh clone. This file is the standing contract.

## Ground rules

1. **Write only inside** this repository (plus `~/.local/share/knot-lite/`, the
   persistent home of the measurement sandbox, outputs, hand-off notes and the E2E home
   `e2e/` with its work copies — never
   keep useful artefacts in a temp directory, and point `KNOT_LITE_LSP_CACHE_DIR`
   there for every run that starts a real language server). Only `index` writes into
   the analysed repository and only under `.knot-lite/`; the language servers' own
   scratch (`<cache>/<repo key>/`: rust-analyzer target dir, jdtls workspace, logs) is
   the one other place knot-lite makes them write to. A real language server must never
   leave a file in the repository: `autobuild` stays off for jdtls (it compiles into
   `target/` otherwise) and L5 proves it. (jdtls may create the two empty output
   directories of a Maven module; no file.)
   Never write into `../knot`, `~/.knot/repos/*` or any other repository. Read-only
   runs of `knot-lite status` on other checkouts are allowed. Never run `index` against `~/.knot/repos/*`.
2. **Rust:** edition 2024 (`rust-version = "1.98"` in `Cargo.toml`), compiler pinned in
   `rust-toolchain.toml` (`1.100.0`, with `rustfmt`, `clippy` and `rust-analyzer`, kept in sync
   with `RUST_TOOLCHAIN` in `.github/workflows/ci.yml` and checked by `make check`); **no `unsafe`**
   (denied in `Cargo.toml`); **no `#[allow]`**;
   `#[expect(..., reason = "...")]` only as a last resort and reported to the human.
   Fix clippy/dupes findings by refactoring — never silence them. Never loosen
   `clippy.toml`/`dupes.toml`.
3. All code, comments and docs in **English**.
4. **Cross-platform:** paths via `std::path`; no shelling out from Rust, except
   `src/lsp/process.rs`, which starts the language servers (the only module allowed to
   spawn them), and the test fixtures' `git init`; Windows executables via `PATHEXT`.
   Process signalling happens only in `src/lsp/process.rs` and `src/lsp/owner.rs`, and only
   for processes carrying the ownership mark of the server that started them (never by name).
5. **Unit tests inside library modules** (`#[cfg(test)] mod tests`). Binaries stay
   thin; their logic lives in the library. The only Rust test outside `src/` is
   `tests/mcp_stdio.rs` (the transport cannot be covered by lib tests). The shell E2E
   suites (`tests/run_*_e2e.sh`, `tests/e2e/lib.sh`) start real language servers and are
   not part of `make check`; run them with `make e2e`. Hermetic gate:
   tests in `src/` never download models, access network, start a real language server
   (an in-process scripted fake, `lsp/fake.rs`, speaks LSP instead; `config_for` turns
   servers off), or read `~/.knot` / the sandbox.
   Measurement tests are `#[ignore]`d in `src/measure/` and run explicitly with
   `KNOT_LITE_SANDBOX` and `KNOT_LITE_MEASURE_OUT` set (both required, no default).
6. After every task `make check` must be green before committing. Commits:
   `phase2(P2.x): <summary>`-style messages, one commit per task.
7. Use the knot MCP tools (`search_hybrid_context`, `find_callers`, `explore_file`)
   when reading `../knot` code.
8. If a plan is wrong about an API or a path, fix it conservatively and record the
   deviation in the plan's Appendix D.
9. Never commit `target/`, `.knot/`, `.knot-lite/`, `.idea/`, `docs/spikes/phase0/results/raw/`, or `docs/PLAN_*.md`.
   Stage files explicitly (no `git add -A`). Push, merge or tag only when the human explicitly asks;
   never push to or merge into `master` unprompted.

## Architecture — mirror knot

- Business logic lives in `cli_tools::run_*`; `mcp_tools/*` are thin wrappers;
  `mcp_handler` is transport-independent (`tools()` + `dispatch()`); binaries are
  minimal.
- The tool surface is knot's names with knot's exact input fields and constraints.
  The drift-guard tests in `mcp_handler.rs` and `mcp_tools/mod.rs` pin it.
- **One server = one repository.** `repo_name` arguments are validated by
  `models::repo_scope` and may only name the served repository (or `all`/`*`).
- **Never write outside `<repo>/.knot-lite/`.** Everything Phase 2 query tools do is read-only.
- Query tools fail as **tool errors** (`isError: true`), never as protocol errors, so
  the LLM can read the diagnostic and self-correct.

## Invariants — one rule, one place

Most bug reports so far were the same rule enforced in one code path and forgotten in its
sibling. Each rule below has **one** implementation and a test that enumerates its cases; a fix
goes into that place and adds its case to that test, never into the caller that was reported.

| Rule | The one place | Its test |
|---|---|---|
| A repository file is read only when the index would read it (regular file; no symlink, of the file or of a directory on the way, to something outside the root, gitignored or under an excluded directory) | `lsp::uri::CanonicalRoot::contains_file`; `LspSession::did_open` takes the root and refuses the rest | `lsp::uri::tests::every_query_time_reader_applies_the_reading_rule` (add every new reader) |
| Every setting is read flag → process environment → `.env` → default, a blank value is unset at every level; clap reads no environment variable | `config::layered` (`resolve`, `resolve_dry_run`, `EnvLayers`); flags over a variable through `config::flag_value`; booleans through `config::parse_switch` | `config::tests::documented_variables_are_the_ones_read` (the README table and the keys read are the same set); `config::tests::every_flag_over_a_variable_counts_a_blank_value_as_unset` (every flag whose help names a variable) |
| Every stdin line that calls for a reply gets exactly one (all but notifications, responses, blank lines), with the code of what is wrong (`-32602` for the params of a known method, `-32601` only for an unknown one, `-32600` for an envelope the SDK cannot read, an `id` above `i64` included) | `mcp_transport::classify` (`rejection`, `has_readable_id`, `params_mismatch_reply`, `is_typed_method`) | `mcp_transport::tests::every_unreadable_line_that_calls_for_a_reply_gets_one`; `a_typed_method_with_params_that_do_not_fit_is_invalid_params` |
| A language server never answers from a document older than its file | `LspSession::refresh_opened`, called by `lsp::target::run_target` before each request | `lsp::session::tests::refresh_reopens_edited_documents_and_closes_the_ones_that_are_gone` |
| A report says what happened, read from the result; it never predicts it. Earlier pre-computed answers a run leaves none of are reported, whatever the policy, the servers or the reason; an outdated pre-computed answer says whether the server answered, was not asked or did not answer | e.g. `precompute::with_removal_note` (every per-language path), read by `cli_tools::index::precompute_warnings` and the `status` details; `query::sources::outdated_note` (every way an outdated answer is served) | `cli_tools::index::tests::a_policy_that_drops_a_language_says_its_data_was_removed` (add every new way data goes); `query::callers::tests::every_outdated_precomputed_answer_says_what_happened` |
| `status` calls an index `present` only when the queries can read its manifest | `index::manifest::read_index_state` (the whole `Manifest`), read by `index::load::read_valid_manifest` | `index::manifest::tests::v1_manifest_the_queries_cannot_read_is_invalid` |
| A file knot does not parse is tier 1 exactly when the index selects it (tier-1 name, UTF-8 text ≤ 256 KiB, not excluded); `status` counts files-only and excluded files by the same rule | `index::chunk::tier1_exclusion`, used by `index::select::select_files` and `capability::scan::classify` | `capability::scan::tests::every_file_without_a_parser_is_counted_as_the_index_treats_it` |
| Pre-computed data is reused only under every `--lsp-*` flag of the run that computed it | `lsp::precompute::manifest_head` (written by `run`, compared by `same_flags`) | `lsp::precompute::tests::every_flag_change_recomputes` |
| `index` writes and deletes only inside a real `.knot-lite/`: no symbolic link at or under it | `index::layout::ensure_no_links`, called by `index::build::prepare_dir` before the first write | `index::layout::tests::ensure_no_links_refuses_every_link_in_the_index_tree` |
| No write of a binary to stdout or stderr panics: a reader that has gone away ends the command quietly with its own exit code, any other failure to write the answer exits 1, a stderr nobody reads drops the line | `cli_tools::deliver` (the answer or the error), `utils::stderr_line` (every other line) | `cli_tools::tests::every_way_writing_the_outcome_fails_ends_without_a_panic`; `utils::tests::no_production_code_uses_a_printing_macro` (no printing macro outside tests) |
| The config `.env` is read only when it is a regular file (or a link to one): a directory, a FIFO or a read error is an empty layer, a line that is not UTF-8 is skipped | `config::read_dotenv` | `config::tests::every_kind_of_env_path_is_read_or_ignored_promptly`; E2E `R52` (a real directory and FIFO) |
| An indexed file changed since the index (edited, removed, not a regular file, swapped for a link the index would not read) is changed to every query, whatever its language: `find_callers` diagnoses `stale_target`, `explore_file` outlines it from the server or gives the indexed outline the stale note | `query::edits::EditedFiles::is_indexed_file_changed`, called by `query::sources` (`file_changed`) and `query::explore::is_stale` | `query::explore::tests::every_changed_indexed_file_gets_the_stale_note` |
| Nothing is logged once a binary's `main` is done: an exit hook (ort releases ONNX Runtime from `.fini_array`) runs after thread-local storage is gone, and formatting an event there aborts the process | `utils::init_logging`, whose `LogGuard` each binary holds for the whole of `main` | `utils::tests::dropping_the_guard_turns_logging_off_at_every_level`; E2E `R51` (index, search, MCP) |
| An argument outside the constraints its tool's `inputSchema` declares (type, numeric and length bounds, required) is rejected naming it, on MCP and CLI alike; nothing is clamped or turned into a default | `models::arguments::check_arguments`, called by `mcp_tools::parse_args` and `cli_tools::check_cli_arguments` (CLI-only counts: `cli_args::at_least_one`) | `mcp_tools::tests::every_argument_outside_its_schema_is_rejected_on_both_surfaces` (driven by the published schemas) |
| A line an answer reports follows the parser's convention (the declaration line, not the doc comment or attribute a server's range starts at) | `query::outline::declaration_lines` (lines of a fresh parse) | `query::outline::tests::outline_lines_follow_the_parser_not_the_server_range` |

When a report names one input (a string `params`, an empty `KNOT_LITE_DRY_RUN`, a link to a
gitignored file), list its siblings first (every malformed shape, every variable, every reader) and
fix the rule for all of them. A README sentence about behaviour is a contract: change both or neither.

## Layout

```
src/
├── lib.rs            module list + crate docs
├── config.rs         Config, OutputFormat, CommonArgs, EmbedSettings, pure resolver
├── error.rs          IndexUnavailable, QueryUnavailable (typed diagnostics, exit code 2)
├── utils.rs          logging (stderr only)
├── measure/          #[cfg(test)] #[ignore] measurement gates: phase2 (M1–M8), lsp (L1–L12), hybrid (H1–H3, M4r, M5r), explore (X1, X2), precompute (L13, L7s), edits (E1, R1, P1)
├── models/           cli_args (clap), params (run_* contracts), arguments (schema check of tool arguments), repo_scope
├── index/            layout, manifest, select, inventory, record_io, encode, shard, edges, lsp_records, chunk, build, reuse, load, search_aux (lazy BM25 + call graph), reparse (fresh file records)
├── lexicon/          tokenize (kl-lex-1), store (lexicon/<rel>.jsonl), bm25
├── embed/            EmbedBatch trait, EmbedSettings, FakeEmbedder, KnotEmbedder
├── graph/            containers (ContainerTable), heuristic (resolve_edges), fanin (caller_fanin)
├── query/            session (QueryServices, IndexCache, EmbedderCache, LSP pool), filters (prefix / glob), render, search + hybrid (pool, coverage, fusion), callers + sources (indexed / live / heuristic per target), explore + explore_refs + outline, files, edits (EditedFiles changed set)
├── lsp/              pool/ (own thread + runtime: mod, factory, slot, start, worker; one lock per language), owner (ownership mark + sweeps), process (the only spawn), session, spec, target, ops, outline (documentSymbol), normalize, request, precompute (heuristic / lsp-refs selection), probe, launch, readiness, preopen, position, uri, settings, sync (edit sync + ledger) (+ fake, tests only)
├── capability/       language labels, which(), lsp_registry, scan, tier model
├── cli_tools/        run_status, run_index, run_* queries, run_cli
├── mcp_tools/        thin tool wrappers (parse_args, query_tool)
├── mcp_handler.rs    tools() + dispatch() + ServerHandler
├── mcp_transport.rs  stdio transport (answers non-JSON lines with -32700)
└── bin/              knot-lite (CLI), knot-lite-mcp (stdio server)
tests/
├── mcp_stdio.rs      the stdio transport (Rust, part of `make check`)
├── run_all_e2e.sh    orchestrator of the E2E suites (`make e2e`)
├── run_{rust,typescript,javascript,java}_e2e.sh   one suite per language (Java also runs Gradle)
├── ci/               install_jdtls.sh (pinned, checksum-verified), seed_gradle.sh, release_notes.sh (CI only)
└── e2e/              lib.sh (helpers, sourced) and fixtures/ (copied to the E2E home, never used in place)
.github/workflows/ci.yml   CI: `make check` (Linux; + macOS on master), `make e2e` (Linux, strict)
.github/workflows/release.yml   GitHub release of a `vX.Y.Z` tag, notes from CHANGELOG.md
```

## Gates

```sh
make check                                  # fmt-check, clippy, cargo test (all targets), dupes
make test-lib                               # fast loop, not a gate
make check CRATE_DIR=docs/spikes/phase0     # the Phase 0 spike crate
make dupes-cleanup                          # stale duplication suppressions
make e2e                                    # the end-to-end suites (real servers; not in `make check`)
make check-all                              # make check + make e2e
```

CI (`.github/workflows/ci.yml`) runs `make check` on every push to `master`/`phase-*` and on pull
requests (Linux; macOS too on `master`), then `make e2e` on Linux in strict mode
(`KNOT_LITE_E2E_REQUIRE_LSP=1`, `KNOT_LITE_E2E_REQUIRE_GRADLE=1`). Pin actions by commit SHA and
server versions explicitly; a CI change is its own `-ci` commit.

Duplication must stay at **0** (see `dupes.toml`): extract a shared, parameterised
helper instead of duplicating code. `docs/spikes/` is excluded from the root gate.

## Adding a tool

1. Input struct in `mcp_tools/<tool>.rs` with `#[mcp_tool]` + `#[derive(JsonSchema,
   serde::Deserialize, Debug)]` and Appendix-A-style `#[json_schema(...)]` constraints.
2. `run_<tool>` in `cli_tools/` returning typed errors (extend `QueryUnavailable` if
   the diagnostic differs).
3. Parameters in `models/params.rs` (`from_cli` + `from_tool`, both unit-tested).
4. Register in `mcp_handler`: `tools()` + `dispatch()` + `EXPECTED_TOOLS` (tests).
5. CLI subcommand in `models/cli_args.rs` mirroring knot's flags, wired in
   `cli_tools::run_cli`.
6. Extend the schema tests in `mcp_tools/mod.rs` (one assertion per constraint) and
   the stdio test if the wire shape changed.
7. Update `README.md` and the plan's tool-surface appendix.

## Local Co-development

To build knot-lite against a local sibling checkout of `knot` (uncommitted):

```toml
# .cargo/config.toml (local, uncommitted): build against the sibling knot checkout
[patch.crates-io]
knot = { path = "../knot" }
```

## Plans

Phase plans (`docs/PLAN_*.md`, gitignored) are working documents provided by the human for execution.

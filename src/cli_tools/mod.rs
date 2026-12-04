//! Business logic entry points (`run_*`) and the CLI driver.

pub mod index;
pub mod query;
pub mod status;

pub use index::{format_index_output, run_index};
pub use query::{
    format_callers_output, format_explore_output, format_files_output, format_search_output,
    run_explore_file, run_find_callers, run_list_files, run_search_hybrid_context,
};
pub use status::{
    StatusExtras, format_status_output, run_status, run_status_probing, run_status_with,
    run_status_with_extras, run_status_with_runtime,
};

use std::io::{IsTerminal as _, Write};

use anyhow::Result;
use serde_json::{Map, Value};

use crate::config::{Config, flag_value};
use crate::error::{CLI_EXIT_QUERY_UNAVAILABLE, CLI_EXIT_USAGE, InvalidArgument, QueryUnavailable};
use crate::lsp::pool::PoolSnapshot;
use crate::mcp_tools::ToolInput as _;
use crate::mcp_tools::explore_file::ExploreFileTool;
use crate::mcp_tools::find_callers::FindCallersTool;
use crate::mcp_tools::list_files::ListFilesTool;
use crate::mcp_tools::search_hybrid_context::SearchHybridContextTool;
use crate::models::arguments::check_arguments;
use crate::models::cli_args::{Cli, Commands};
use crate::models::params::{CallersParams, ExploreParams, FilesParams, IndexParams, SearchParams};
use crate::models::repo_scope::check_repo_scope_str;
use crate::query::session::QueryServices;

/// Run one CLI command and return its rendered output (printed by the binary).
pub fn run_cli(cli: Cli) -> Result<String> {
    check_cli_arguments(&cli.command)?;
    let cfg = Config::load_cli(&cli.common)?;
    match cli.command {
        Commands::Index(ref args) => {
            let params = IndexParams::from_cli(args);
            let value = run_index(&cfg, &params)?;
            Ok(format_index_output(&value, args.output))
        }
        Commands::Status { output, probe_lsp } => {
            let report = if probe_lsp {
                run_status_probing(&cfg)?
            } else {
                run_status(&cfg)?
            };
            Ok(format_status_output(&report, output))
        }
        Commands::Search {
            ref query,
            max_results,
            ref repo,
            ref kinds,
            ref path,
            output,
        } => {
            check_scope(&cfg, repo.as_deref())?;
            let services = QueryServices::real(&cfg.embed);
            let params = SearchParams::from_cli(
                query.clone(),
                max_results,
                kinds.as_deref(),
                path.as_deref(),
            );
            let value = run_search_hybrid_context(&cfg, &services, &params)?;
            Ok(format_search_output(&value, output))
        }
        Commands::Callers {
            ref entity_name,
            ref repo,
            max_targets,
            ref kinds,
            no_lsp,
            output,
        } => {
            check_scope(&cfg, repo.as_deref())?;
            let services = QueryServices::real(&cfg.embed);
            let params =
                CallersParams::from_cli(entity_name.clone(), max_targets, kinds.as_deref(), no_lsp);
            let value = run_find_callers(&cfg, &services, &params)?;
            report_started_servers(&services);
            Ok(format_callers_output(&value, output))
        }
        Commands::Explore {
            ref file_path,
            ref repo,
            include_markup,
            output,
        } => {
            check_scope(&cfg, repo.as_deref())?;
            let services = QueryServices::real(&cfg.embed);
            let params = ExploreParams::from_cli(file_path.clone(), include_markup);
            let value = run_explore_file(&cfg, &services, &params)?;
            Ok(format_explore_output(&value, output))
        }
        Commands::Files {
            ref path,
            ref repo,
            output,
        } => {
            check_scope(&cfg, repo.as_deref())?;
            let services = QueryServices::real(&cfg.embed);
            let params = FilesParams::from_cli(path.as_deref());
            let value = run_list_files(&cfg, &services, &params)?;
            Ok(format_files_output(&value, output))
        }
    }
}

/// Tell a person at a terminal which language servers this call had to start
/// (they take seconds; the answer alone would not say why it was slow).
fn report_started_servers(services: &QueryServices) {
    if !std::io::stderr().is_terminal() {
        return;
    }
    for line in services.lsp_runtime().iter().flat_map(started_server_lines) {
        crate::utils::stderr_line(line);
    }
}

/// `lsp: rust-analyzer ready in 12.4 s` for every server that is running.
fn started_server_lines(snapshot: &PoolSnapshot) -> Vec<String> {
    snapshot
        .slots
        .values()
        .filter(|slot| slot.state == "ready")
        .filter_map(|slot| {
            let ready_ms = slot.ready_ms?;
            Some(format!(
                "lsp: {} ready in {:.1} s",
                slot.server,
                ready_ms as f64 / 1000.0
            ))
        })
        .collect()
}

/// Write a command's outcome and return the process exit code: the answer on
/// `out`, an error on `err`. A reader that has gone away (broken pipe) ends
/// the command quietly with its own code, any other failure to write the
/// answer is reported on `err` and exits 1, and a message `err` cannot take is
/// dropped: nothing panics (`print!` would).
pub fn deliver(result: Result<String>, out: &mut impl Write, err: &mut impl Write) -> u8 {
    match result {
        Ok(answer) => match out.write_all(answer.as_bytes()).and_then(|()| out.flush()) {
            Ok(()) => 0,
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => 0,
            Err(e) => {
                writeln!(err, "error: failed to write the output: {e}").ok();
                1
            }
        },
        Err(e) => {
            writeln!(err, "error: {e:#}").ok();
            exit_code_for(&e)
        }
    }
}

/// Map an error to the process exit code (§9.3).
pub fn exit_code_for(error: &anyhow::Error) -> u8 {
    if error.downcast_ref::<QueryUnavailable>().is_some() {
        CLI_EXIT_QUERY_UNAVAILABLE
    } else if error.downcast_ref::<InvalidArgument>().is_some() {
        CLI_EXIT_USAGE
    } else {
        1
    }
}

/// Hold a query subcommand's arguments to the constraints its MCP tool
/// publishes, with the check `parse_args` applies too
/// ([`check_arguments`]): an argument outside them is a usage error naming
/// the flag, never adjusted.
pub fn check_cli_arguments(command: &Commands) -> std::result::Result<(), InvalidArgument> {
    let Some(mut call) = tool_arguments(command) else {
        return Ok(());
    };
    check_arguments(&call.schema, &mut call.args).map_err(|error| InvalidArgument {
        argument: cli_name(call.subcommand, &error.name),
        problem: error.problem,
    })
}

/// A query subcommand as a call of its MCP tool.
struct ToolCall {
    /// The subcommand (`search`).
    subcommand: &'static str,
    /// The tool's published input schema.
    schema: Map<String, Value>,
    /// The arguments as the schema names them.
    args: Map<String, Value>,
}

/// A query subcommand as its tool's call: a blank optional flag is left out
/// (unset), `--repo` goes to the scope check.
fn tool_arguments(command: &Commands) -> Option<ToolCall> {
    let optional = |value: &Option<String>| flag_value(value.as_deref()).map(Value::from);
    let (subcommand, schema, args) = match command {
        Commands::Index(_) | Commands::Status { .. } => return None,
        Commands::Search {
            query,
            max_results,
            kinds,
            path,
            ..
        } => (
            "search",
            SearchHybridContextTool::input_schema(),
            vec![
                ("query", Some(Value::from(query.as_str()))),
                ("max_results", Some(Value::from(*max_results))),
                ("kinds", optional(kinds)),
                ("path", optional(path)),
            ],
        ),
        Commands::Callers {
            entity_name,
            max_targets,
            kinds,
            ..
        } => (
            "callers",
            FindCallersTool::input_schema(),
            vec![
                ("entity_name", Some(Value::from(entity_name.as_str()))),
                ("max_targets", max_targets.map(Value::from)),
                ("kinds", optional(kinds)),
            ],
        ),
        Commands::Explore {
            file_path,
            include_markup,
            ..
        } => (
            "explore",
            ExploreFileTool::input_schema(),
            vec![
                ("file_path", Some(Value::from(file_path.as_str()))),
                ("include_markup", Some(Value::from(*include_markup))),
            ],
        ),
        Commands::Files { path, .. } => (
            "files",
            ListFilesTool::input_schema(),
            vec![("path", optional(path))],
        ),
    };
    let args = args
        .into_iter()
        .filter_map(|(name, value)| Some((name.to_owned(), value?)))
        .collect();
    Some(ToolCall {
        subcommand,
        schema,
        args,
    })
}

/// How the CLI names the tool argument `name` of `subcommand`: its long
/// flag (`--max-results`) or, for a positional one, `<QUERY>`.
fn cli_name(subcommand: &str, name: &str) -> String {
    let command = <Cli as clap::CommandFactory>::command();
    let arg = command
        .find_subcommand(subcommand)
        .and_then(|sub| sub.get_arguments().find(|arg| arg.get_id() == name))
        .map(|arg| arg.get_long().map(str::to_owned));
    match arg {
        Some(Some(long)) => format!("--{long}"),
        _ => format!("<{}>", name.to_uppercase()),
    }
}

fn check_scope(cfg: &Config, repo: Option<&str>) -> Result<()> {
    check_repo_scope_str(repo, &cfg.repo_name).map_err(|e| anyhow::anyhow!("{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{CommonArgs, OutputFormat};

    fn cli_for(tmp: &tempfile::TempDir, command: Commands) -> Cli {
        Cli {
            common: CommonArgs {
                repo_path: Some(tmp.path().to_string_lossy().into_owned()),
                repo_name: Some("demo".to_string()),
            },
            command,
        }
    }

    /// A stdout or stderr: one that takes everything, or one whose every
    /// write (or only its flush) fails with `kind`.
    enum Sink {
        Takes(Vec<u8>),
        FailsWrite(std::io::ErrorKind),
        FailsFlush(std::io::ErrorKind),
    }

    impl Write for Sink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            match self {
                Self::Takes(taken) => taken.extend_from_slice(buf),
                Self::FailsWrite(kind) => return Err((*kind).into()),
                Self::FailsFlush(_) => {}
            }
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            match self {
                Self::FailsFlush(kind) => Err((*kind).into()),
                _ => Ok(()),
            }
        }
    }

    impl Sink {
        fn text(&self) -> String {
            match self {
                Self::Takes(taken) => String::from_utf8_lossy(taken).into_owned(),
                _ => String::new(),
            }
        }
    }

    /// Every way writing the outcome can fail ends with an exit code, never a
    /// panic (#50): a reader that has gone away is quiet, any other failure of
    /// the answer exits 1, an error keeps its code whatever becomes of stderr.
    #[test]
    fn every_way_writing_the_outcome_fails_ends_without_a_panic() {
        use std::io::ErrorKind::{BrokenPipe, StorageFull};
        let answer = || -> Result<String> { Ok("ok\n".into()) };
        let usage = || -> Result<String> {
            Err(InvalidArgument {
                argument: "--max-results".to_owned(),
                problem: "must be at most 100 (got 1000)".to_owned(),
            }
            .into())
        };
        let takes = || Sink::Takes(vec![]);
        let gone = || Sink::FailsWrite(BrokenPipe);
        let full = || Sink::FailsWrite(StorageFull);
        let wrote = "error: failed to write the output: ";
        let invalid = "error: invalid value for --max-results";
        check("answer written", answer(), (takes(), takes()), (0, ""));
        check("reader gone", answer(), (gone(), takes()), (0, ""));
        let at_flush = Sink::FailsFlush(BrokenPipe);
        check(
            "reader gone at flush",
            answer(),
            (at_flush, takes()),
            (0, ""),
        );
        check("disk full", answer(), (full(), takes()), (1, wrote));
        check(
            "disk full, stderr gone",
            answer(),
            (full(), gone()),
            (1, ""),
        );
        check(
            "error",
            usage(),
            (takes(), takes()),
            (CLI_EXIT_USAGE, invalid),
        );
        check(
            "error, stderr gone",
            usage(),
            (takes(), gone()),
            (CLI_EXIT_USAGE, ""),
        );
        let other = Err(anyhow::anyhow!("boom"));
        check(
            "other error, stderr gone",
            other,
            (takes(), gone()),
            (1, ""),
        );
    }

    /// `deliver(result)` with `(stdout, stderr)` exits `code`, writes the
    /// answer to stdout when it takes it, and writes a message starting with
    /// `message` (none when empty) to stderr when it takes it.
    fn check(case: &str, result: Result<String>, sinks: (Sink, Sink), expected: (u8, &str)) {
        let ((mut out, mut err), (code, message)) = (sinks, expected);
        let answered = result.as_ref().ok().cloned();
        assert_eq!(deliver(result, &mut out, &mut err), code, "{case}");
        assert!(err.text().starts_with(message), "{case}: {}", err.text());
        assert_eq!(message.is_empty(), err.text().is_empty(), "{case}");
        if let (Some(answer), Sink::Takes(_)) = (answered, &out) {
            assert_eq!(out.text(), answer, "{case}");
        }
    }

    #[test]
    fn run_cli_status_json_on_tempdir() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cli = cli_for(
            &tmp,
            Commands::Status {
                probe_lsp: false,
                output: OutputFormat::Json,
            },
        );
        let out = run_cli(cli).expect("status must succeed");
        let parsed: serde_json::Value = serde_json::from_str(&out).expect("JSON output");
        assert_eq!(
            parsed.get("schema").and_then(serde_json::Value::as_str),
            Some("knot-lite/status/v1")
        );
    }

    #[test]
    fn run_cli_callers_not_indexed_maps_to_exit_2() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cli = cli_for(
            &tmp,
            Commands::Callers {
                entity_name: "foo".to_string(),
                repo: None,
                max_targets: None,
                kinds: None,
                no_lsp: false,
                output: OutputFormat::Table,
            },
        );
        let err = run_cli(cli).expect_err("no index");
        assert!(err.to_string().contains("has no index"), "{err}");
        assert_eq!(exit_code_for(&err), 2);
    }

    #[test]
    fn run_cli_foreign_repo_flag_errors_with_exit_1() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cli = cli_for(
            &tmp,
            Commands::Callers {
                entity_name: "foo".to_string(),
                repo: Some("other".to_string()),
                max_targets: None,
                kinds: None,
                no_lsp: false,
                output: OutputFormat::Table,
            },
        );
        let err = run_cli(cli).expect_err("foreign repo");
        assert!(err.to_string().contains("not served here"), "{err}");
        assert_eq!(exit_code_for(&err), 1);
    }

    #[test]
    fn started_servers_are_listed_with_their_ready_time() {
        use crate::lsp::pool::SlotSnapshot;

        let slot = |state: &str, server: &str, ready_ms: Option<u64>| SlotSnapshot {
            state: state.to_owned(),
            server: server.to_owned(),
            version: String::new(),
            pid: None,
            ready_ms,
            uptime_s: None,
            rss_mib: None,
            attempts: 0,
            diagnostic: None,
        };
        let snapshot = PoolSnapshot {
            slots: std::collections::BTreeMap::from([
                ("java".to_owned(), slot("not_started", "jdtls", None)),
                (
                    "rust".to_owned(),
                    slot("ready", "rust-analyzer", Some(12_400)),
                ),
                (
                    "ts".to_owned(),
                    slot("failed", "typescript-language-server", None),
                ),
            ]),
        };
        assert_eq!(
            started_server_lines(&snapshot),
            vec!["lsp: rust-analyzer ready in 12.4 s".to_owned()]
        );
    }

    #[test]
    fn exit_code_for_plain_error_is_1() {
        let err = anyhow::anyhow!("boom");
        assert_eq!(exit_code_for(&err), 1);
    }

    #[test]
    fn run_cli_files_on_fixture_index_renders_table() {
        let (tmp, cfg) = crate::index::build::test_support::fixture();
        let mut fake = crate::embed::fake::FakeEmbedder::new(16);
        crate::index::build::build_index(
            &cfg,
            &mut fake,
            &crate::index::build::test_support::opts(),
            None,
            &mut |_| {},
        )
        .expect("build");

        let cli = cli_for(
            &tmp,
            Commands::Files {
                path: None,
                repo: None,
                output: OutputFormat::Table,
            },
        );
        let out = run_cli(cli).expect("files must succeed");
        assert!(out.contains("PATH") && out.contains("src/lib.rs"), "{out}");
    }
}

//! Thin MCP tool wrappers over the `cli_tools::run_*` functions.
//!
//! Every tool file declares the `#[mcp_tool]` input struct (Appendix A) and a
//! one-line `handle` that delegates here; the shared machinery keeps each tool
//! file tiny and the diagnostics identical.

use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::config::{Config, OutputFormat};
use crate::mcp_handler::KnotLiteMcpHandler;
use crate::models::arguments::check_arguments;
use crate::models::repo_scope::check_repo_scope;
use crate::query::session::QueryServices;
use rust_mcp_sdk::schema::{CallToolError, CallToolRequestParams, CallToolResult, TextContent};

pub mod explore_file;
pub mod find_callers;
pub mod list_files;
pub mod search_hybrid_context;
pub mod status;

/// Specification for executing a query tool inside MCP.
pub(crate) struct QueryToolSpec<T, P> {
    pub to_params: fn(T) -> P,
    pub run: fn(&Config, &QueryServices, &P) -> anyhow::Result<Value>,
    pub format: fn(&Value, OutputFormat) -> String,
}

/// A tool input struct whose published `inputSchema` [`parse_args`] enforces.
pub(crate) trait ToolInput: DeserializeOwned {
    /// The input schema `tools/list` advertises (`json_schema()` of the struct).
    fn input_schema() -> Map<String, Value>;
}

/// Implements [`ToolInput`] for `#[mcp_tool]` input structs.
macro_rules! impl_tool_input {
    ($($tool:ty),+ $(,)?) => {
        $(
            impl $crate::mcp_tools::ToolInput for $tool {
                fn input_schema() -> serde_json::Map<String, serde_json::Value> {
                    <$tool>::json_schema()
                }
            }
        )+
    };
}

impl_tool_input!(
    explore_file::ExploreFileTool,
    find_callers::FindCallersTool,
    list_files::ListFilesTool,
    search_hybrid_context::SearchHybridContextTool,
    status::StatusTool,
);

/// Deserialize tool arguments after checking every one against the published
/// schema ([`check_arguments`]: types, numeric and length bounds, required
/// ones), then validating and removing `repo_name`. A `repo_name` array is
/// knot's documented form the schema does not model: it skips the check and
/// goes to the scope check as it is.
pub(crate) fn parse_args<T: ToolInput>(
    tool: &str,
    params: &CallToolRequestParams,
    served_repo: &str,
) -> Result<T, CallToolError> {
    let invalid = |e: &dyn std::fmt::Display| {
        CallToolError::from_message(format!("invalid arguments for {tool}: {e}"))
    };
    let mut args = params.arguments.clone().unwrap_or_default();
    let repo_name = args.get("repo_name").cloned();
    if repo_name.as_ref().is_some_and(Value::is_array) {
        args.remove("repo_name");
    }
    check_arguments(&T::input_schema(), &mut args).map_err(|e| invalid(&e))?;
    if let Err(e) = check_repo_scope(repo_name.as_ref(), served_repo) {
        return Err(CallToolError::from_message(format!("{tool}: {e}")));
    }
    args.remove("repo_name");
    serde_json::from_value(Value::Object(args)).map_err(|e| invalid(&e))
}

/// Common body of the four query tools.
///
/// The runner is synchronous and may wait for a language server, so it runs on
/// a blocking thread: the async runtime keeps serving other requests (P3-D16).
pub(crate) async fn query_tool<T, P>(
    tool: &str,
    params: CallToolRequestParams,
    handler: &KnotLiteMcpHandler,
    spec: QueryToolSpec<T, P>,
) -> Result<CallToolResult, CallToolError>
where
    T: ToolInput,
    P: Send + 'static,
{
    let cfg = handler.config()?.clone();
    let args = parse_args::<T>(tool, &params, &cfg.repo_name)?;
    let tool_params = (spec.to_params)(args);
    let services = Arc::clone(&handler.services);
    let run = spec.run;
    let joined = tokio::task::spawn_blocking(move || run(&cfg, &services, &tool_params)).await;
    let outcome = joined
        .map_err(|error| CallToolError::from_message(format!("{tool}: internal error: {error}")))?;
    match outcome {
        Ok(json) => {
            let markdown = (spec.format)(&json, OutputFormat::Markdown);
            let mut result =
                CallToolResult::text_content(vec![TextContent::new(markdown, None, None)]);
            if let Value::Object(obj) = json {
                result = result.with_structured_content(obj);
            }
            Ok(result)
        }
        Err(e) => Err(CallToolError::from_message(format!("{e:#}"))),
    }
}

/// Generates the delegating `handle` method of one query tool.
///
/// The logic lives once, in [`query_tool` philosophy]; a tool only wires its
/// input type, its `cli_tools::run_*` runner, and its formatter.
macro_rules! impl_query_tool_handle {
    ($tool:ty, $name:literal, $params:ty, $run:path, $format:path) => {
        impl $tool {
            /// Handle a tool call by delegating to the shared query machinery.
            pub async fn handle(
                params: rust_mcp_sdk::schema::CallToolRequestParams,
                handler: &crate::mcp_handler::KnotLiteMcpHandler,
            ) -> Result<rust_mcp_sdk::schema::CallToolResult, rust_mcp_sdk::schema::CallToolError>
            {
                $crate::mcp_tools::query_tool::<Self, _>(
                    $name,
                    params,
                    handler,
                    $crate::mcp_tools::QueryToolSpec {
                        to_params: <$params>::from_tool,
                        run: $run,
                        format: $format,
                    },
                )
                .await
            }
        }
    };
}
pub(crate) use impl_query_tool_handle;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp_tools::find_callers::FindCallersTool;
    use rust_mcp_sdk::schema::{ClientCapabilities, RequestMetaObject, Tool};
    use serde_json::json;

    fn call_params(name: &str, args: serde_json::Map<String, Value>) -> CallToolRequestParams {
        CallToolRequestParams {
            name: name.to_string(),
            arguments: Some(args),
            input_responses: None,
            request_state: None,
            meta: RequestMetaObject::new("2026-07-28", ClientCapabilities::default()),
        }
    }

    fn all_tools() -> Vec<Tool> {
        crate::mcp_handler::KnotLiteMcpHandler::tools()
    }

    fn tool_named(name: &str) -> Tool {
        all_tools()
            .into_iter()
            .find(|tool| tool.name == name)
            .unwrap_or_else(|| panic!("tool {name} not registered"))
    }

    fn schema_map(tool: &Tool) -> &serde_json::Map<String, Value> {
        tool.input_schema
            .extra
            .as_ref()
            .unwrap_or_else(|| panic!("no schema properties on {}", tool.name))
    }

    fn property<'a>(tool: &'a Tool, name: &str) -> &'a Value {
        schema_map(tool)
            .get("properties")
            .and_then(Value::as_object)
            .and_then(|props| props.get(name))
            .unwrap_or_else(|| panic!("property {name} missing on {}", tool.name))
    }

    #[test]
    fn all_tools_have_valid_names() {
        for tool in all_tools() {
            assert!(!tool.name.is_empty());
            assert!(
                tool.name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c == '_'),
                "unexpected tool name {}",
                tool.name
            );
        }
    }

    #[test]
    fn all_tools_have_descriptions() {
        for tool in all_tools() {
            assert!(tool.description.as_deref().is_some_and(|d| !d.is_empty()));
        }
    }

    #[test]
    fn descriptions_contain_phase2_keywords() {
        let search = tool_named("search_hybrid_context").description.unwrap();
        for needle in [
            "BM25 keyword channel",
            "knot's kind-aware re-rank",
            "reciprocal-rank fusion",
        ] {
            assert!(search.contains(needle), "{needle} missing in {search}");
        }
        assert!(!search.contains("no keyword channel"), "{search}");
        assert!(
            tool_named("find_callers")
                .description
                .unwrap()
                .contains("heuristic")
        );
        for name in [
            "search_hybrid_context",
            "find_callers",
            "explore_file",
            "list_files",
        ] {
            assert!(
                tool_named(name)
                    .description
                    .unwrap()
                    .contains("knot-lite index")
            );
        }
    }

    #[test]
    fn explore_file_describes_reference_sources_and_outline() {
        let explore = tool_named("explore_file").description.unwrap();
        for needle in [
            "'refs_provenance'",
            "'lsp-live'",
            "'lsp-indexed'",
            "'heuristic'",
            "'outline.provenance' = 'lsp-live'",
            "'indexed': false",
        ] {
            assert!(explore.contains(needle), "{needle} missing in {explore}");
        }
    }

    #[test]
    fn descriptions_contain_phase3_keywords() {
        let callers = tool_named("find_callers").description.unwrap();
        for needle in [
            "provenance 'lsp-live'",
            "'lsp-indexed' when pre-computed by `knot-lite index`",
            "provenance 'heuristic'",
            "Every target states its provenance.",
            "language-server answers are limited to the first 10 targets per call",
        ] {
            assert!(callers.contains(needle), "{needle} missing in {callers}");
        }
        assert!(
            !callers.contains("language servers are not used yet"),
            "the Phase 2 wording is stale"
        );
        let status = tool_named("status").description.unwrap();
        assert!(
            status.ends_with(
                "For tier-3 languages it also shows whether the language server is running, its version and memory use, and whether language-server results were pre-computed."
            ),
            "{status}"
        );
    }

    #[test]
    fn path_fields_describe_knot_globs() {
        for name in ["list_files", "search_hybrid_context"] {
            let tool = tool_named(name);
            let description = property(&tool, "path")["description"]
                .as_str()
                .unwrap()
                .to_owned();
            assert!(
                description.starts_with(
                    "Optional repo-relative directory prefix (e.g. 'src/api', matched on a path boundary) or glob pattern (segments: `*` segment wildcard, `**` any depth, `?` one char)."
                ),
                "{name}: {description}"
            );
            assert!(!description.contains("not supported"), "{description}");
            let tool_description = tool.description.unwrap();
            assert!(
                !tool_description.contains("rejected"),
                "{name}: {tool_description}"
            );
        }
    }

    #[test]
    fn find_callers_describes_knot_tier_ladder() {
        let callers = tool_named("find_callers").description.unwrap();
        assert!(
            callers.contains(
                "exact name → signature prefix (queries containing '(', e.g. `accept(List`) → name prefix (queries under 4 characters, case-insensitive) → fuzzy substring (queries of 4+ characters"
            ),
            "{callers}"
        );
        assert!(
            !callers.contains("not available in this version"),
            "{callers}"
        );
    }

    #[test]
    fn all_tools_have_input_schema() {
        for tool in all_tools() {
            assert_eq!(tool.input_schema.type_(), "object");
        }
    }

    #[test]
    fn required_fields_match_appendix_a() {
        let required = |name: &str| -> Vec<String> {
            schema_map(&tool_named(name))
                .get("required")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default()
        };
        assert_eq!(required("search_hybrid_context"), vec!["query".to_string()]);
        assert_eq!(required("find_callers"), vec!["entity_name".to_string()]);
        assert_eq!(required("explore_file"), vec!["file_path".to_string()]);
        assert!(required("list_files").is_empty());
        assert!(required("status").is_empty());
    }

    #[test]
    fn all_tools_have_optional_repo_name() {
        for tool in all_tools() {
            let prop = property(&tool, "repo_name");
            let desc = prop
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default();
            assert!(desc.contains("'all'"), "{}: {desc}", tool.name);
            assert!(desc.contains("comma-separated"), "{}: {desc}", tool.name);
        }
    }

    #[test]
    fn schema_constraints_match_appendix_a() {
        let search = tool_named("search_hybrid_context");
        let max_results = property(&search, "max_results");
        assert_eq!(max_results.get("minimum").and_then(Value::as_i64), Some(1));
        assert_eq!(
            max_results.get("maximum").and_then(Value::as_i64),
            Some(100)
        );
        assert_eq!(max_results.get("default").and_then(Value::as_i64), Some(5));
        let query = property(&search, "query");
        assert_eq!(query.get("minLength").and_then(Value::as_u64), Some(1));
        assert_eq!(query.get("maxLength").and_then(Value::as_u64), Some(500));

        let callers = tool_named("find_callers");
        let kinds = property(&callers, "kinds");
        assert_eq!(kinds.get("maxLength").and_then(Value::as_u64), Some(1024));
        let max_targets = property(&callers, "max_targets");
        assert_eq!(max_targets.get("minimum").and_then(Value::as_i64), Some(1));
        assert_eq!(
            max_targets.get("maximum").and_then(Value::as_i64),
            Some(500)
        );
        assert_eq!(max_targets.get("default").and_then(Value::as_i64), Some(25));
        let entity_name = property(&callers, "entity_name");
        assert_eq!(
            entity_name.get("minLength").and_then(Value::as_u64),
            Some(1)
        );
        assert_eq!(
            entity_name.get("maxLength").and_then(Value::as_u64),
            Some(255)
        );

        let explore = tool_named("explore_file");
        let file_path = property(&explore, "file_path");
        assert_eq!(file_path.get("minLength").and_then(Value::as_u64), Some(1));

        let files = tool_named("list_files");
        let path = property(&files, "path");
        assert_eq!(path.get("maxLength").and_then(Value::as_u64), Some(500));

        // The runners' defaults and caps are the published ones.
        use crate::query::callers::{DEFAULT_MAX_TARGETS, MAX_TARGETS_CAP};
        use crate::query::search::{DEFAULT_MAX_RESULTS, MAX_RESULTS_CAP};
        let as_usize = |value: &Value| value.as_u64().and_then(|n| usize::try_from(n).ok());
        for (field, default, cap) in [
            (max_results, DEFAULT_MAX_RESULTS, MAX_RESULTS_CAP),
            (max_targets, DEFAULT_MAX_TARGETS, MAX_TARGETS_CAP),
        ] {
            assert_eq!(as_usize(&field["default"]), Some(default), "{field}");
            assert_eq!(as_usize(&field["maximum"]), Some(cap), "{field}");
        }
    }

    #[test]
    fn parse_args_rejects_missing_required() {
        let params = call_params("find_callers", serde_json::Map::new());
        let err = parse_args::<FindCallersTool>("find_callers", &params, "demo").unwrap_err();
        assert!(
            err.to_string()
                .starts_with("invalid arguments for find_callers"),
            "{}",
            err
        );
    }

    #[test]
    fn parse_args_accepts_repo_name_array_of_self() {
        let mut args = serde_json::Map::new();
        args.insert("entity_name".to_string(), json!("E"));
        args.insert("repo_name".to_string(), json!(["demo", "all"]));
        let params = call_params("find_callers", args);
        let tool: FindCallersTool = parse_args("find_callers", &params, "demo").expect("parse");
        assert_eq!(tool.entity_name, "E");
    }

    fn args_with(name: &str, value: &str) -> serde_json::Map<String, Value> {
        let mut args = serde_json::Map::new();
        args.insert(name.to_string(), json!(value));
        args
    }

    fn parse_error<T: ToolInput + std::fmt::Debug>(
        tool: &str,
        args: serde_json::Map<String, Value>,
    ) -> String {
        parse_args::<T>(tool, &call_params(tool, args), "demo")
            .unwrap_err()
            .to_string()
    }

    /// `entity_name` outside its published 1..=255 characters is rejected (#27).
    #[test]
    fn parse_args_enforces_entity_name_length() {
        let err = parse_error::<FindCallersTool>("find_callers", args_with("entity_name", ""));
        assert_eq!(
            err,
            "invalid arguments for find_callers: 'entity_name' must be at least 1 character(s) long (got 0)"
        );
        let err = parse_error::<FindCallersTool>(
            "find_callers",
            args_with("entity_name", &"x".repeat(256)),
        );
        assert_eq!(
            err,
            "invalid arguments for find_callers: 'entity_name' must be at most 255 characters long (got 256)"
        );
        // The bound counts characters, not bytes.
        for name in ["x".repeat(255), "é".repeat(255)] {
            let params = call_params("find_callers", args_with("entity_name", &name));
            let tool: FindCallersTool = parse_args("find_callers", &params, "demo").expect("parse");
            assert_eq!(tool.entity_name, name);
        }
    }

    /// A `query` over its published 500 characters is rejected (#26).
    #[test]
    fn parse_args_enforces_query_length() {
        use crate::mcp_tools::search_hybrid_context::SearchHybridContextTool;
        let err = parse_error::<SearchHybridContextTool>(
            "search_hybrid_context",
            args_with("query", &"x".repeat(501)),
        );
        assert!(err.contains("'query' must be at most 500"), "{err}");
        let params = call_params(
            "search_hybrid_context",
            args_with("query", &"x".repeat(500)),
        );
        parse_args::<SearchHybridContextTool>("search_hybrid_context", &params, "demo")
            .expect("500 characters are accepted");
    }

    /// Every declared string bound is enforced, optional fields included.
    #[test]
    fn parse_args_enforces_optional_string_lengths() {
        use crate::mcp_tools::explore_file::ExploreFileTool;
        use crate::mcp_tools::list_files::ListFilesTool;
        use crate::mcp_tools::status::StatusTool;
        let mut args = args_with("entity_name", "target");
        args.insert("kinds".to_string(), json!("x".repeat(1025)));
        let err = parse_error::<FindCallersTool>("find_callers", args);
        assert!(err.contains("'kinds' must be at most 1024"), "{err}");
        let err = parse_error::<ListFilesTool>("list_files", args_with("path", ""));
        assert!(err.contains("'path' must be at least 1"), "{err}");
        let err = parse_error::<ExploreFileTool>("explore_file", args_with("file_path", ""));
        assert!(err.contains("'file_path' must be at least 1"), "{err}");
        let err = parse_error::<StatusTool>("status", args_with("repo_name", &"a".repeat(256)));
        assert!(err.contains("'repo_name' must be at most 255"), "{err}");
        // Non-string values are left to the type checks (repo_name arrays stay accepted).
        let mut args = args_with("entity_name", "target");
        args.insert("repo_name".to_string(), json!(["demo"]));
        let params = call_params("find_callers", args);
        parse_args::<FindCallersTool>("find_callers", &params, "demo").expect("array repo_name");
    }

    /// `parse_args` of the tool named `tool`, served repository `demo`.
    fn parse_any(tool: &str, args: serde_json::Map<String, Value>) -> Result<(), String> {
        use crate::mcp_tools::explore_file::ExploreFileTool;
        use crate::mcp_tools::list_files::ListFilesTool;
        use crate::mcp_tools::search_hybrid_context::SearchHybridContextTool;
        use crate::mcp_tools::status::StatusTool;
        let params = call_params(tool, args);
        let outcome = match tool {
            "search_hybrid_context" => {
                parse_args::<SearchHybridContextTool>(tool, &params, "demo").map(drop)
            }
            "find_callers" => parse_args::<FindCallersTool>(tool, &params, "demo").map(drop),
            "explore_file" => parse_args::<ExploreFileTool>(tool, &params, "demo").map(drop),
            "list_files" => parse_args::<ListFilesTool>(tool, &params, "demo").map(drop),
            "status" => parse_args::<StatusTool>(tool, &params, "demo").map(drop),
            other => panic!("a new tool: add {other} here and to `cli_subcommand`"),
        };
        outcome.map_err(|e| e.to_string())
    }

    /// The CLI subcommand of a tool, if it has one with arguments.
    fn cli_subcommand(tool: &str) -> Option<&'static str> {
        match tool {
            "search_hybrid_context" => Some("search"),
            "find_callers" => Some("callers"),
            "explore_file" => Some("explore"),
            "list_files" => Some("files"),
            _ => None,
        }
    }

    /// A value `property` accepts: its lower bounds, or `demo` for the scope.
    fn valid_value(name: &str, property: &Value) -> Value {
        let types = property["type"].to_string();
        if name == "repo_name" {
            json!("demo")
        } else if types.contains("integer") {
            property.get("minimum").cloned().unwrap_or(json!(1))
        } else if types.contains("boolean") {
            json!(true)
        } else {
            let length = property["minLength"].as_u64().unwrap_or(1).max(1);
            json!("a".repeat(usize::try_from(length).expect("length")))
        }
    }

    /// The values just outside each bound `property` declares, and its
    /// bounds themselves (which must pass).
    fn bound_cases(property: &Value) -> (Vec<Value>, Vec<Value>) {
        let (mut outside, mut inside) = (Vec::new(), Vec::new());
        let text = |n: u64| json!("a".repeat(usize::try_from(n).expect("length")));
        if let Some(min) = property["minimum"].as_i64() {
            outside.push(json!(min - 1));
            inside.push(json!(min));
        }
        if let Some(max) = property["maximum"].as_i64() {
            outside.push(json!(max + 1));
            inside.push(json!(max));
        }
        if let Some(min) = property["minLength"].as_u64().filter(|&min| min > 0) {
            outside.push(text(min - 1));
            inside.push(text(min));
        }
        if let Some(max) = property["maxLength"].as_u64() {
            outside.push(text(max + 1));
            inside.push(text(max));
        }
        (outside, inside)
    }

    /// The `knot-lite` argv for `subcommand` with `args` (the positional
    /// first; booleans as switches).
    fn cli_argv(subcommand: &str, args: &serde_json::Map<String, Value>) -> Vec<String> {
        use clap::CommandFactory as _;
        let cli = crate::models::cli_args::Cli::command();
        let sub = cli.find_subcommand(subcommand).expect("subcommand");
        let mut argv = vec!["knot-lite".to_owned(), subcommand.to_owned()];
        let mut flags = Vec::new();
        for (name, value) in args {
            let arg = sub
                .get_arguments()
                .find(|arg| arg.get_id() == name.as_str())
                .unwrap_or_else(|| {
                    panic!("`{subcommand}` has no argument for the tool's '{name}'")
                });
            let text = value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned);
            match (arg.get_long(), value) {
                (None, _) => argv.push(text),
                (Some(long), Value::Bool(on)) => {
                    if *on {
                        flags.push(format!("--{long}"));
                    }
                }
                (Some(long), _) => flags.extend([format!("--{long}"), text]),
            }
        }
        argv.extend(flags);
        argv
    }

    /// Whether the CLI turns `argv` down: clap itself, or the schema check.
    fn cli_rejects(argv: &[String]) -> Result<(), String> {
        use clap::Parser as _;
        let cli = match crate::models::cli_args::Cli::try_parse_from(argv) {
            Ok(cli) => cli,
            Err(error) => return Err(error.to_string()),
        };
        crate::cli_tools::check_cli_arguments(&cli.command).map_err(|e| e.to_string())
    }

    /// The rule of the module: an argument outside the constraints its tool
    /// publishes is rejected, naming it, on both surfaces; nothing is clamped
    /// (#26, #27 for strings; the numeric bounds were clamped). Driven by the
    /// published schemas, so a new argument is covered without listing it.
    #[test]
    fn every_argument_outside_its_schema_is_rejected_on_both_surfaces() {
        let mut checked = 0;
        for tool in all_tools() {
            let schema = schema_map(&tool);
            let properties = schema["properties"].as_object().expect("properties");
            let required: Vec<&str> = schema
                .get("required")
                .and_then(Value::as_array)
                .map(|names| names.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let base: serde_json::Map<String, Value> = required
                .iter()
                .map(|name| ((*name).to_owned(), valid_value(name, &properties[*name])))
                .collect();
            for (name, property) in properties {
                let argument = Argument {
                    tool: &tool.name,
                    name,
                    required: required.contains(&name.as_str()),
                    base: &base,
                };
                checked += argument.check_bounds(property);
            }
        }
        assert!(checked >= 15, "the schemas lost their bounds: {checked}");
    }

    /// One tool argument under test, the tool's required ones set.
    struct Argument<'a> {
        tool: &'a str,
        name: &'a str,
        required: bool,
        base: &'a serde_json::Map<String, Value>,
    }

    impl Argument<'_> {
        fn with(&self, value: &Value) -> serde_json::Map<String, Value> {
            let mut args = self.base.clone();
            args.insert(self.name.to_owned(), value.clone());
            args
        }

        /// The CLI subcommand that takes the argument (`--repo` is the scope
        /// check's).
        fn cli(&self) -> Option<&'static str> {
            cli_subcommand(self.tool).filter(|_| self.name != "repo_name")
        }

        /// Both surfaces turn down the values just outside the argument's
        /// bounds and take the bounds; how many outside values were checked.
        fn check_bounds(&self, property: &Value) -> usize {
            let (outside, inside) = bound_cases(property);
            for value in &outside {
                let error = parse_any(self.tool, self.with(value)).expect_err("outside");
                assert!(
                    error.contains(&format!("'{}' must be", self.name)),
                    "{error}"
                );
                // A blank optional flag is unset on the CLI, not an error.
                let blank_optional = value == "" && !self.required;
                let Some(subcommand) = self.cli().filter(|_| !blank_optional) else {
                    continue;
                };
                let argv = cli_argv(subcommand, &self.with(value));
                let error = cli_rejects(&argv).expect_err(&format!("{argv:?}"));
                assert!(error.starts_with("invalid value for"), "{error}");
            }
            for value in &inside {
                // Within its bounds, a repository name that is not this one is
                // still turned down by the scope check.
                let accepted = parse_any(self.tool, self.with(value));
                assert!(
                    accepted.is_ok()
                        || (self.name == "repo_name"
                            && accepted
                                .as_ref()
                                .is_err_and(|e| e.contains("not served here"))),
                    "a bound is accepted: {accepted:?}"
                );
                let Some(subcommand) = self.cli() else {
                    continue;
                };
                let argv = cli_argv(subcommand, &self.with(value));
                cli_rejects(&argv).unwrap_or_else(|e| panic!("{argv:?}: {e}"));
            }
            outside.len()
        }
    }

    /// Wrong types and integral floats, on the MCP side (the CLI's types are
    /// clap's).
    #[test]
    fn arguments_of_the_wrong_type_are_rejected_and_integral_floats_accepted() {
        use crate::mcp_tools::search_hybrid_context::SearchHybridContextTool;
        let search = |max_results: Value| {
            let mut args = args_with("query", "q");
            args.insert("max_results".to_owned(), max_results);
            args
        };
        for (value, problem) in [
            (json!(2.5), "'max_results' must be an integer (got 2.5)"),
            (json!("5"), "'max_results' must be an integer (got \"5\")"),
            (json!(0), "'max_results' must be at least 1 (got 0)"),
            (json!(1000), "'max_results' must be at most 100 (got 1000)"),
        ] {
            let error =
                parse_error::<SearchHybridContextTool>("search_hybrid_context", search(value));
            assert_eq!(
                error,
                format!("invalid arguments for search_hybrid_context: {problem}")
            );
        }
        let params = call_params("search_hybrid_context", search(json!(7.0)));
        let tool: SearchHybridContextTool =
            parse_args("search_hybrid_context", &params, "demo").expect("7.0 is an integer");
        assert_eq!(tool.max_results, Some(7));
        let error =
            parse_error::<SearchHybridContextTool>("search_hybrid_context", serde_json::Map::new());
        assert_eq!(
            error,
            "invalid arguments for search_hybrid_context: 'query' is required"
        );
    }

    #[test]
    fn parse_args_rejects_foreign_repo() {
        let mut args = serde_json::Map::new();
        args.insert("entity_name".to_string(), json!("E"));
        args.insert("repo_name".to_string(), json!("other"));
        let params = call_params("find_callers", args);
        let err = parse_args::<FindCallersTool>("find_callers", &params, "demo").unwrap_err();
        assert!(err.to_string().contains("not served here"), "{err}");
    }

    #[tokio::test]
    async fn query_tool_not_indexed_message() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cfg = crate::config::test_support::config_for(tmp.path().to_path_buf());
        let handler = KnotLiteMcpHandler::new(cfg);
        let mut args = serde_json::Map::new();
        args.insert("entity_name".to_string(), json!("foo"));
        let params = call_params("find_callers", args);
        let err = query_tool::<FindCallersTool, _>(
            "find_callers",
            params,
            &handler,
            QueryToolSpec {
                to_params: crate::models::params::CallersParams::from_tool,
                run: crate::cli_tools::run_find_callers,
                format: crate::cli_tools::format_callers_output,
            },
        )
        .await
        .unwrap_err();
        let text = err.to_string();
        assert!(text.contains("has no index"), "{text}");
        assert!(text.contains("`status`"), "{text}");
    }

    /// A handler whose runners never touch a repository (dry-run configs are
    /// refused by `config()`, so this one serves an empty temp directory).
    fn handler_for_runner_tests() -> (tempfile::TempDir, KnotLiteMcpHandler) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cfg = crate::config::test_support::config_for(tmp.path().to_path_buf());
        (tmp, KnotLiteMcpHandler::new(cfg))
    }

    fn find_callers_params() -> CallToolRequestParams {
        let mut args = serde_json::Map::new();
        args.insert("entity_name".to_string(), json!("x"));
        call_params("find_callers", args)
    }

    fn slow_runner(
        _cfg: &Config,
        _services: &QueryServices,
        _params: &(),
    ) -> anyhow::Result<Value> {
        std::thread::sleep(std::time::Duration::from_millis(400));
        Ok(json!({"ok": true}))
    }

    fn panicking_runner(
        _cfg: &Config,
        _services: &QueryServices,
        _params: &(),
    ) -> anyhow::Result<Value> {
        panic!("the runner panicked");
    }

    fn unit_spec(
        run: fn(&Config, &QueryServices, &()) -> anyhow::Result<Value>,
    ) -> QueryToolSpec<FindCallersTool, ()> {
        QueryToolSpec {
            to_params: |_| (),
            run,
            format: |_, _| String::new(),
        }
    }

    #[test]
    fn query_tools_run_on_blocking_pool() {
        // Source-level guard: the runner is handed to `spawn_blocking`, never called inline.
        let source = include_str!("mod.rs");
        let start = source
            .find("pub(crate) async fn query_tool")
            .expect("query_tool");
        let end = source[start..].find("/// Generates").expect("end") + start;
        let body = &source[start..end];
        assert!(body.contains("spawn_blocking"), "{body}");
        assert!(
            !body.contains("(spec.run)("),
            "the runner must not run on the async thread"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_slow_query_does_not_block_the_async_runtime() {
        let (_tmp, handler) = handler_for_runner_tests();
        let started = std::time::Instant::now();
        let (result, ticked_after) = tokio::join!(
            query_tool::<FindCallersTool, _>(
                "find_callers",
                find_callers_params(),
                &handler,
                unit_spec(slow_runner),
            ),
            async {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                started.elapsed()
            }
        );
        assert!(result.is_ok());
        // On a single-threaded runtime the timer can only fire while the
        // runner is NOT occupying the thread.
        assert!(
            ticked_after < std::time::Duration::from_millis(300),
            "the runtime was blocked for {ticked_after:?}"
        );
    }

    #[tokio::test]
    async fn a_panicking_runner_becomes_a_tool_error() {
        let (_tmp, handler) = handler_for_runner_tests();
        let err = query_tool::<FindCallersTool, _>(
            "find_callers",
            find_callers_params(),
            &handler,
            unit_spec(panicking_runner),
        )
        .await
        .unwrap_err();
        let text = err.to_string();
        assert!(text.starts_with("find_callers: internal error:"), "{text}");
    }
}

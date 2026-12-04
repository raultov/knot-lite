//! `index` subcommand execution and output formatting.

use anyhow::Context as _;
use serde_json::Value;

use crate::config::{Config, OutputFormat};
use crate::embed::EmbedBatch;
use crate::embed::knot_embedder::{KnotEmbedder, validate_model_name};
use crate::index::build::{BuildOptions, ProgressEvent, build_index};
use crate::index::manifest::LspManifest;
use crate::index::select::select_files;
use crate::lsp::launch::start_pool;
use crate::lsp::pool::LspPool;
use crate::lsp::precompute::{PrecomputePolicy, removed_data_notes};
use crate::models::params::IndexParams;
use crate::query::render::{Column, RenderDoc, RenderSection, render, str_at, u64_at};
use crate::query::session::CLI_READY_WAIT;

/// `index` — build or refresh the repository index with knot's real embedder.
pub fn run_index(cfg: &Config, params: &IndexParams) -> anyhow::Result<Value> {
    let model_choice = params.embed_model.as_deref().unwrap_or(&cfg.embed.model);
    validate_model_name(model_choice)?;
    let mut embedder = KnotEmbedder::init(model_choice, &cfg.embed.cache_dir)?;
    let quiet = params.quiet;
    let pool = precompute_pool(cfg, params)?;
    run_index_with(cfg, params, &mut embedder, pool.as_ref(), &mut |event| {
        if !quiet {
            report_progress(&event);
        }
    })
}

/// The pool pre-computation asks, when there is anything to ask. Creating it
/// starts no server: a warm re-index whose languages are all reused never does.
/// With language servers off there is none: the requested policy still runs,
/// so unchanged languages keep their pre-computed data and the others are
/// `skipped`.
fn precompute_pool(cfg: &Config, params: &IndexParams) -> anyhow::Result<Option<LspPool>> {
    let policy = params.lsp.policy;
    if !cfg.lsp.enabled || policy == PrecomputePolicy::None {
        return Ok(None);
    }
    // Only TypeScript and Rust servers use the file list (files opened up
    // front); the default policy is Java only.
    let files = if policy == PrecomputePolicy::All {
        select_files(&cfg.repo_path)?.parse_rel
    } else {
        Vec::new()
    };
    Ok(start_pool(cfg, &files, CLI_READY_WAIT, None))
}

/// Run `build_index` with an injected embedder, pool and progress listener (tests).
pub fn run_index_with(
    cfg: &Config,
    params: &IndexParams,
    embedder: &mut dyn EmbedBatch,
    pool: Option<&LspPool>,
    progress: &mut dyn FnMut(ProgressEvent),
) -> anyhow::Result<Value> {
    let opts = BuildOptions {
        force: params.force,
        commit_mode: params.commit_mode,
        jobs: params.jobs.unwrap_or_else(|| {
            std::thread::available_parallelism().map_or(4, std::num::NonZero::get)
        }),
        batch_size: params.batch_size,
        lsp: params.lsp.clone(),
    };
    let pool = pool.filter(|_| cfg.lsp.enabled);
    let mut report = build_index(cfg, embedder, &opts, pool, progress)?;
    let warnings = precompute_warnings(cfg, params.lsp.policy, report.lsp.as_ref());
    report.warnings.extend(warnings);
    serde_json::to_value(&report).context("failed to serialize the index report")
}

/// What the pre-computation stage did that the caller may not expect, read
/// from the stage's own result (never a prediction): that nothing was
/// computed with servers off, which languages kept their data, and, for
/// every policy, each language whose earlier pre-computed data the run
/// removed, with the reason.
fn precompute_warnings(
    cfg: &Config,
    policy: PrecomputePolicy,
    manifest: Option<&LspManifest>,
) -> Vec<String> {
    let mut warnings = Vec::new();
    if !cfg.lsp.enabled && policy != PrecomputePolicy::None {
        let kept: Vec<&str> = manifest
            .into_iter()
            .flat_map(|manifest| &manifest.languages)
            .filter(|(_, lang)| lang.status == "reused")
            .map(|(name, _)| name.as_str())
            .collect();
        let kept = if kept.is_empty() {
            String::new()
        } else {
            format!("; kept the pre-computed data of {}", kept.join(", "))
        };
        warnings.push(format!(
            "language servers are off (KNOT_LITE_LSP=off): nothing was pre-computed (policy {}){kept}",
            policy.as_str()
        ));
    }
    warnings.extend(manifest.map(removed_data_notes).unwrap_or_default());
    warnings
}

/// Render a `knot-lite/index-run/v1` document.
pub fn format_index_output(value: &Value, format: OutputFormat) -> String {
    render(&index_doc(value), value, format)
}

fn report_progress(event: &ProgressEvent) {
    let line = match event {
        ProgressEvent::Stage { name } => format!("index: {name}…"),
        ProgressEvent::Embedded { done, total } => format!("index: embed {done}/{total}"),
        ProgressEvent::LspTargets { lang, done, total } => {
            format!("index: lsp [{}] {done}/{total}", lang.dir_name())
        }
        ProgressEvent::Done { total_ms } => {
            let secs = (*total_ms as f64) / 1000.0;
            format!("index: done in {secs:.1} s")
        }
    };
    crate::utils::stderr_line(line);
}

/// `computed — 198/200 targets, 15234 edges` for one pre-computed language.
fn lsp_language_text(row: &Value) -> String {
    let count = |key: &str| u64_at(row, &[key]).unwrap_or(0);
    let mut text = format!(
        "{} — {}/{} targets, {} edges",
        str_at(row, &["status"]).unwrap_or("-"),
        count("targets_ok"),
        count("targets_selected"),
        count("edges")
    );
    if let Some(diagnostic) = str_at(row, &["diagnostic"]).filter(|d| !d.is_empty()) {
        text.push_str(&format!(" ({diagnostic})"));
    }
    text
}

/// Build the format-agnostic document for a `knot-lite/index-run/v1` value.
pub fn index_doc(value: &Value) -> RenderDoc {
    let repo_name = str_at(value, &["repo", "name"]).unwrap_or("-");
    let repo_path = str_at(value, &["repo", "path"]).unwrap_or("-");
    let mode = str_at(value, &["commit_mode"]).unwrap_or("gitignore");
    let model = str_at(value, &["embedding", "model"]).unwrap_or("-");
    let dim = u64_at(value, &["embedding", "dim"]).unwrap_or(0);
    let encoding = str_at(value, &["embedding", "encoding"]).unwrap_or("-");
    let total_ms = u64_at(value, &["timings_ms", "total"]).unwrap_or(0);
    let secs = (total_ms as f64) / 1000.0;

    let summary = vec![
        format!("commit_mode: {mode}"),
        format!("embedding: {model} ({dim}, {encoding})"),
        format!("time: {secs:.1} s"),
    ];

    let mut rows = Vec::new();

    if let Some(counts) = value.get("counts").and_then(Value::as_object) {
        for (k, v) in counts {
            rows.push(vec![format!("counts.{k}"), v.to_string()]);
        }
    }
    if let Some(vectors) = value.get("vectors").and_then(Value::as_object) {
        for (k, v) in vectors {
            rows.push(vec![format!("vectors.{k}"), v.to_string()]);
        }
    }
    if let Some(files) = value.get("files").and_then(Value::as_object) {
        for (k, v) in files {
            rows.push(vec![format!("files.{k}"), v.to_string()]);
        }
    }
    if let Some(resolver) = value.get("resolver").and_then(Value::as_object) {
        for (k, v) in resolver {
            rows.push(vec![format!("resolver.{k}"), v.to_string()]);
        }
    }
    if let Some(timings) = value.get("timings_ms").and_then(Value::as_object) {
        for (k, v) in timings {
            rows.push(vec![format!("timings_ms.{k}"), v.to_string()]);
        }
    }
    if let Some(languages) = value.pointer("/lsp/languages").and_then(Value::as_object) {
        for (language, row) in languages {
            rows.push(vec![format!("lsp.{language}"), lsp_language_text(row)]);
        }
    }

    let notes = value
        .get("warnings")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(ToString::to_string))
                .collect()
        })
        .unwrap_or_default();

    RenderDoc {
        title: format!("knot-lite index — repository '{repo_name}' ({repo_path})"),
        summary,
        sections: vec![RenderSection {
            caption: None,
            heading: None,
            columns: vec![Column::left("ITEM"), Column::right("VALUE")],
            rows,
        }],
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::test_support::config_for;
    use crate::embed::fake::FakeEmbedder;
    use crate::index::layout::IndexLayout;
    use crate::lsp::fake::{FakeServers, fixture_target_script};
    use crate::lsp::precompute::PrecomputeOptions;

    #[test]
    fn index_json_has_schema_and_counts() {
        let tmp = tempfile::tempdir().expect("tempdir");
        crate::index::fixture::write_fixture_repo(tmp.path()).expect("fixture");
        let cfg = config_for(tmp.path().to_path_buf());
        let params = IndexParams {
            force: false,
            commit_mode: None,
            embed_model: None,
            jobs: Some(2),
            batch_size: 16,
            quiet: true,
            lsp: PrecomputeOptions::default(),
        };
        let mut fake = FakeEmbedder::new(16);
        let mut events = Vec::new();
        let value =
            run_index_with(&cfg, &params, &mut fake, None, &mut |e| events.push(e)).expect("run");
        assert_eq!(value["schema"], crate::index::build::INDEX_RUN_SCHEMA_V1);
        assert!(value["counts"]["entities"].as_u64().unwrap() > 0);
        assert!(!events.is_empty());

        let table = format_index_output(&value, OutputFormat::Table);
        assert!(
            table.contains("knot-lite index — repository 'demo'"),
            "{table}"
        );
        assert!(
            table.contains("ITEM") && table.contains("counts.entities"),
            "{table}"
        );
    }

    #[test]
    fn index_twice_reports_reuse() {
        let tmp = tempfile::tempdir().expect("tempdir");
        crate::index::fixture::write_fixture_repo(tmp.path()).expect("fixture");
        let cfg = config_for(tmp.path().to_path_buf());
        let params = IndexParams {
            force: false,
            commit_mode: None,
            embed_model: None,
            jobs: Some(2),
            batch_size: 16,
            quiet: true,
            lsp: PrecomputeOptions::default(),
        };
        let mut fake1 = FakeEmbedder::new(16);
        let val1 = run_index_with(&cfg, &params, &mut fake1, None, &mut |_| {}).expect("run 1");
        let embedded1 = val1["vectors"]["embedded"].as_u64().unwrap();

        let mut fake2 = FakeEmbedder::new(16);
        let val2 = run_index_with(&cfg, &params, &mut fake2, None, &mut |_| {}).expect("run 2");
        assert_eq!(val2["vectors"]["reused"].as_u64().unwrap(), embedded1);
        assert_eq!(val2["vectors"]["embedded"].as_u64().unwrap(), 0);
    }

    #[test]
    fn index_rejects_unknown_model_via_validate() {
        let err = validate_model_name("unknown-model-xyz").expect_err("must fail");
        assert!(err.to_string().contains("unknown-model-xyz"));
    }
    /// The fixture repository with language servers on and Rust pre-computed
    /// for every target with at least two callers (only `target`).
    fn precompute_setup() -> (tempfile::TempDir, Config, IndexParams) {
        let tmp = tempfile::tempdir().expect("tempdir");
        crate::index::fixture::write_fixture_repo(tmp.path()).expect("fixture");
        let mut cfg = config_for(tmp.path().to_path_buf());
        cfg.lsp.enabled = true;
        let params = IndexParams {
            force: false,
            commit_mode: None,
            embed_model: None,
            jobs: Some(2),
            batch_size: 16,
            quiet: true,
            lsp: PrecomputeOptions {
                policy: PrecomputePolicy::All,
                min_fanin: 2,
                ..PrecomputeOptions::default()
            },
        };
        (tmp, cfg, params)
    }

    /// Index with a fresh fake pool; returns the report and the servers it started.
    fn index_with_fake_pool(
        root: &std::path::Path,
        cfg: &Config,
        params: &IndexParams,
    ) -> (Value, usize) {
        let servers = FakeServers::new(fixture_target_script(root));
        let starts = servers.starts();
        let pool = servers.pool();
        let mut fake = FakeEmbedder::new(16);
        let value = run_index_with(cfg, params, &mut fake, Some(&pool), &mut |_| {}).expect("run");
        (value, starts.load(std::sync::atomic::Ordering::SeqCst))
    }

    #[test]
    fn index_warm_rerun_starts_no_server() {
        let (tmp, cfg, params) = precompute_setup();
        let (first, started) = index_with_fake_pool(tmp.path(), &cfg, &params);
        assert_eq!(first["lsp"]["languages"]["rust"]["status"], "computed");
        assert_eq!(first["counts"]["lsp_targets"], 1);
        assert!(
            first["counts"]["lsp_edges"].as_u64().unwrap() >= 3,
            "{first}"
        );
        assert_eq!(first["counts"]["lsp_edge_shards"], 2);
        assert_eq!(started, 1);

        let (second, started) = index_with_fake_pool(tmp.path(), &cfg, &params);
        assert_eq!(second["lsp"]["languages"]["rust"]["status"], "reused");
        assert_eq!(started, 0, "nothing changed: no server may start");
        assert_eq!(second["counts"]["lsp_edges"], first["counts"]["lsp_edges"]);
    }

    #[test]
    fn a_reused_language_does_not_inflate_the_stage_time() {
        use crate::index::manifest::{read_manifest, write_manifest_atomic};

        let (tmp, cfg, params) = precompute_setup();
        index_with_fake_pool(tmp.path(), &cfg, &params);
        // Pretend the run that computed Rust took ten minutes.
        let layout = IndexLayout::for_repo(tmp.path());
        let mut manifest = read_manifest(&layout.manifest).expect("manifest");
        manifest
            .lsp
            .as_mut()
            .expect("lsp table")
            .languages
            .get_mut("rust")
            .expect("rust")
            .ms = 600_000;
        write_manifest_atomic(&layout.manifest, &manifest).expect("write");

        let (second, started) = index_with_fake_pool(tmp.path(), &cfg, &params);
        assert_eq!(started, 0);
        assert_eq!(second["lsp"]["languages"]["rust"]["status"], "reused");
        // The language keeps the time of the run that computed it...
        assert_eq!(second["lsp"]["languages"]["rust"]["ms"], 600_000);
        // ...but this run's stage took no such time.
        assert!(
            second["timings_ms"]["lsp"].as_u64().unwrap() < 60_000,
            "{}",
            second["timings_ms"]
        );
    }

    /// Index with language servers off (no pool, whatever the caller passes).
    fn index_with_servers_off(cfg: &Config, params: &IndexParams) -> Value {
        let mut cfg = cfg.clone();
        cfg.lsp.enabled = false;
        let pool = FakeServers::new(fixture_target_script(&cfg.repo_path)).pool();
        let mut fake = FakeEmbedder::new(16);
        run_index_with(&cfg, params, &mut fake, Some(&pool), &mut |_| {}).expect("run")
    }

    #[test]
    fn index_lsp_off_computes_nothing() {
        let (tmp, cfg, params) = precompute_setup();
        let value = index_with_servers_off(&cfg, &params);
        assert_eq!(value["lsp"]["languages"]["rust"]["status"], "skipped");
        assert_eq!(value["counts"]["lsp_edges"], 0);
        let warnings = value["warnings"].to_string();
        assert!(warnings.contains("KNOT_LITE_LSP=off"), "{warnings}");
        assert!(warnings.contains("policy all"), "{warnings}");
        let table = format_index_output(&value, OutputFormat::Table);
        assert!(table.contains("KNOT_LITE_LSP=off"), "{table}");
        assert!(!IndexLayout::for_repo(tmp.path()).lsp_edges().exists());
    }

    /// `KNOT_LITE_LSP=off` never removes pre-computed data the files still
    /// match: it is read with servers off (#28).
    #[test]
    fn index_lsp_off_keeps_precomputed_data_of_unchanged_languages() {
        let (tmp, cfg, params) = precompute_setup();
        let (first, _) = index_with_fake_pool(tmp.path(), &cfg, &params);
        let layout = IndexLayout::for_repo(tmp.path());

        let second = index_with_servers_off(&cfg, &params);
        assert_eq!(second["lsp"]["languages"]["rust"]["status"], "reused");
        assert_eq!(second["counts"]["lsp_edges"], first["counts"]["lsp_edges"]);
        assert!(layout.lsp_edges().exists() && layout.lsp_targets().exists());

        // A changed Rust file makes the data unusable: it goes, and nothing replaces it.
        let lib = tmp.path().join("src/lib.rs");
        let text = std::fs::read_to_string(&lib).expect("read");
        std::fs::write(&lib, format!("{text}\npub fn added() {{}}\n")).expect("edit");
        let third = index_with_servers_off(&cfg, &params);
        assert_eq!(third["lsp"]["languages"]["rust"]["status"], "skipped");
        assert_eq!(third["counts"]["lsp_edges"], 0);
        assert!(!layout.lsp_edges().exists());
    }

    /// The language servers of one run.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Servers {
        On,
        Off,
        /// On, but the server program is missing: nothing gets answered.
        Missing,
    }

    /// What happens to the repository before the run.
    #[derive(Debug, Clone, Copy)]
    enum Change {
        Unchanged,
        EditRust,
        DeleteRust,
    }

    /// One way a run removes the Rust data of an earlier `--lsp-precompute all`.
    #[derive(Debug)]
    struct Removal {
        policy: PrecomputePolicy,
        min_fanin: usize,
        servers: Servers,
        change: Change,
        why: &'static str,
    }

    fn index_with(cfg: &Config, params: &IndexParams, servers: Servers) -> Value {
        match servers {
            Servers::On => index_with_fake_pool(&cfg.repo_path, cfg, params).0,
            Servers::Off => index_with_servers_off(cfg, params),
            Servers::Missing => {
                let pool = FakeServers::missing().pool();
                let mut fake = FakeEmbedder::new(16);
                run_index_with(cfg, params, &mut fake, Some(&pool), &mut |_| {}).expect("run")
            }
        }
    }

    fn assert_the_removal_is_reported(case: &Removal) {
        use crate::capability::languages::LspLang;
        use crate::capability::lsp_registry::LspStatus;

        let (tmp, cfg, params) = precompute_setup();
        let rust_targets = IndexLayout::for_repo(tmp.path()).lsp_targets_for(LspLang::Rust);
        index_with_fake_pool(tmp.path(), &cfg, &params);
        assert!(rust_targets.exists(), "{case:?}");
        let lib = tmp.path().join("src/lib.rs");
        match case.change {
            Change::Unchanged => {}
            Change::EditRust => {
                let text = std::fs::read_to_string(&lib).expect("read");
                std::fs::write(&lib, format!("{text}\npub fn added() {{}}\n")).expect("edit");
            }
            Change::DeleteRust => {
                std::fs::remove_file(&lib).expect("rm lib.rs");
                std::fs::remove_file(tmp.path().join("src/util.rs")).expect("rm util.rs");
            }
        }
        let run = IndexParams {
            lsp: PrecomputeOptions {
                policy: case.policy,
                min_fanin: case.min_fanin,
                ..params.lsp.clone()
            },
            ..params
        };
        let value = index_with(&cfg, &run, case.servers);
        let rust = &value["lsp"]["languages"]["rust"];
        assert!(
            !matches!(rust["status"].as_str(), Some("computed" | "reused")) && rust["edges"] == 0,
            "{case:?}: {rust}"
        );
        // A run that asked a missing server lists the targets that failed.
        assert_eq!(
            rust_targets.exists(),
            case.servers == Servers::Missing,
            "{case:?}"
        );

        let note = format!("{}: {}", crate::lsp::precompute::REMOVED_NOTE, case.why);
        let warnings: Vec<&str> = value["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(
            warnings
                .iter()
                .any(|w| w.starts_with("rust: ") && w.contains(&note)),
            "{case:?}: {warnings:?}"
        );
        assert!(!warnings.iter().any(|w| w.contains("kept")), "{warnings:?}");
        let servers_off_line = warnings.iter().any(|w| w.contains("KNOT_LITE_LSP=off"));
        assert_eq!(
            servers_off_line,
            case.servers == Servers::Off && case.policy != PrecomputePolicy::None,
            "{case:?}: {warnings:?}"
        );
        let run_diagnostic = value["lsp"]["languages"]["rust"]["diagnostic"].to_string();
        assert!(run_diagnostic.contains(&note), "{case:?}: {run_diagnostic}");

        let found = |_| LspStatus::Found {
            server: "rust-analyzer".to_owned(),
            path: "/bin/rust-analyzer".to_owned(),
        };
        let status = crate::cli_tools::status::run_status_with(&cfg, &found).expect("status");
        let status_diagnostic =
            status["index"]["details"]["lsp"]["languages"]["rust"]["diagnostic"].to_string();
        assert!(status_diagnostic.contains(&note), "{case:?}: {status}");
        let table = crate::cli_tools::status::format_status_output(&status, OutputFormat::Table);
        assert!(table.contains(&note), "{case:?}: {table}");

        // Nothing left to remove: the next run has nothing to say about it.
        let again = index_with(&cfg, &run, case.servers);
        assert!(
            !again["warnings"]
                .to_string()
                .contains(crate::lsp::precompute::REMOVED_NOTE),
            "{case:?}: {again}"
        );
    }

    /// The report says what happened to earlier pre-computed data, read from
    /// the run itself, whatever removed it and whatever the policy and the
    /// servers (#36, #39, #41): the warnings, the language's diagnostic of
    /// the run and the one `status` shows.
    #[test]
    fn a_policy_that_drops_a_language_says_its_data_was_removed() {
        use Change::{DeleteRust, EditRust, Unchanged};
        use PrecomputePolicy::{All, Auto};
        use Servers::{Missing, Off, On};

        let none = PrecomputePolicy::None;
        let cases = [
            (Auto, 2, On, Unchanged, "policy auto does not select rust"),
            (Auto, 2, Off, Unchanged, "policy auto does not select rust"),
            (none, 2, On, Unchanged, "policy none does not select rust"),
            (none, 2, Off, Unchanged, "policy none does not select rust"),
            (All, 3, Off, Unchanged, "the pre-computation flags changed"),
            (All, 2, Off, EditRust, "its files changed"),
            (All, 2, Missing, EditRust, "its files changed"),
            (All, 2, On, DeleteRust, "no rust file is left"),
            (All, 2, Off, DeleteRust, "no rust file is left"),
            (Auto, 2, On, DeleteRust, "no rust file is left"),
            (none, 2, Off, DeleteRust, "no rust file is left"),
        ];
        for (policy, min_fanin, servers, change, why) in cases {
            assert_the_removal_is_reported(&Removal {
                policy,
                min_fanin,
                servers,
                change,
                why,
            });
        }
    }

    #[test]
    fn index_lsp_off_names_what_it_kept_and_what_it_removed() {
        let (tmp, cfg, params) = precompute_setup();
        index_with_fake_pool(tmp.path(), &cfg, &params);
        let kept = index_with_servers_off(&cfg, &params)["warnings"].to_string();
        assert!(
            kept.contains("kept the pre-computed data of rust"),
            "{kept}"
        );
        assert!(!kept.contains("removed"), "{kept}");

        // Other flags: the data no longer answers the question asked.
        let other = IndexParams {
            lsp: PrecomputeOptions {
                min_fanin: 3,
                ..params.lsp.clone()
            },
            ..params
        };
        let value = index_with_servers_off(&cfg, &other);
        assert_eq!(value["lsp"]["languages"]["rust"]["status"], "skipped");
        let removed = value["warnings"].to_string();
        assert!(
            removed
                .contains("earlier pre-computed data removed: the pre-computation flags changed"),
            "{removed}"
        );
        assert!(!removed.contains("kept"), "{removed}");
        assert!(!IndexLayout::for_repo(tmp.path()).lsp_targets().exists());
    }

    #[test]
    fn policy_none_removes_data_from_a_previous_index() {
        let (tmp, cfg, params) = precompute_setup();
        index_with_fake_pool(tmp.path(), &cfg, &params);
        let layout = IndexLayout::for_repo(tmp.path());
        assert!(layout.lsp_edges().exists() && layout.lsp_targets().exists());

        let none = IndexParams {
            lsp: PrecomputeOptions {
                policy: PrecomputePolicy::None,
                ..params.lsp.clone()
            },
            ..params
        };
        let mut fake = FakeEmbedder::new(16);
        let value = run_index_with(&cfg, &none, &mut fake, None, &mut |_| {}).expect("run");
        assert_eq!(value["lsp"]["policy"], "none");
        assert!(!layout.lsp_edges().exists(), "stale edges would be served");
        assert!(!layout.lsp_targets().exists());
        assert_eq!(value["counts"]["lsp_edges"], 0);

        // With nothing left to remove the stage does not even appear.
        let mut fake = FakeEmbedder::new(16);
        let value = run_index_with(&cfg, &none, &mut fake, None, &mut |_| {}).expect("run");
        assert!(value["lsp"].is_null());
    }

    #[test]
    fn index_table_lists_the_precomputed_languages() {
        let (tmp, cfg, params) = precompute_setup();
        let (value, _) = index_with_fake_pool(tmp.path(), &cfg, &params);
        let table = format_index_output(&value, OutputFormat::Table);
        assert!(table.contains("lsp.rust"), "{table}");
        assert!(table.contains("computed"), "{table}");
    }
}

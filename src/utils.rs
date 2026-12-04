//! Logging setup (stderr) and shared runtime helpers.
//!
//! All logging goes to **stderr**: stdout carries the CLI result or the MCP
//! stdio stream and must never be polluted (P1-D13 makes this a hard gate).

use anyhow::Result;
use tracing::Subscriber;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::{EnvFilter, Registry, reload};

/// Default log level for the CLI binary.
pub const CLI_LOG_LEVEL: &str = "error";

/// Default log level for the MCP server binary.
pub const MCP_LOG_LEVEL: &str = "info";

/// Logging stays on while this guard lives and is turned off when it is
/// dropped. A binary holds it for the whole of `main`: the exit hooks of a
/// dependency (ort releases ONNX Runtime from `.fini_array`) log after the
/// main thread's thread-local storage is gone, where formatting an event
/// panics and aborts the process.
#[must_use = "logging is turned off as soon as the guard is dropped"]
pub struct LogGuard {
    filter: reload::Handle<EnvFilter, Registry>,
}

impl Drop for LogGuard {
    fn drop(&mut self) {
        // Fails only when the subscriber is gone, and then nothing logs anyway.
        self.filter.reload(EnvFilter::new("off")).ok();
    }
}

/// Initialise `tracing` with the `configured` filter (the value of `RUST_LOG`
/// from the process environment or the knot-lite `.env`; `default_level` when
/// it is unset or invalid), writing to stderr without ANSI colours, until the
/// returned guard is dropped.
pub fn init_logging(default_level: &str, configured: Option<&str>) -> Result<LogGuard> {
    let (subscriber, guard) = log_subscriber(default_level, configured, std::io::stderr);
    subscriber
        .try_init()
        .map_err(|e| anyhow::anyhow!("failed to initialize logging: {e}"))?;
    Ok(guard)
}

/// The subscriber `init_logging` installs, writing to `writer`, and the guard
/// that turns it off.
fn log_subscriber<W>(
    default_level: &str,
    configured: Option<&str>,
    writer: W,
) -> (impl Subscriber + Send + Sync + 'static, LogGuard)
where
    W: for<'w> MakeWriter<'w> + Send + Sync + 'static,
{
    let (filter, handle) = reload::Layer::new(log_filter(default_level, configured));
    let subscriber = Registry::default().with(filter).with(
        tracing_subscriber::fmt::layer()
            .with_writer(writer)
            .with_ansi(false),
    );
    (subscriber, LogGuard { filter: handle })
}

/// The filter `configured` describes, or the one of `default_level` when it
/// is unset or not a valid directive list.
fn log_filter(default_level: &str, configured: Option<&str>) -> EnvFilter {
    configured
        .and_then(|directives| EnvFilter::try_new(directives).ok())
        .unwrap_or_else(|| EnvFilter::new(default_level))
}

/// Write one line to stderr. A stderr nobody reads any more drops it, where
/// `eprintln!` would panic; the command's answer goes through
/// [`crate::cli_tools::deliver`].
pub fn stderr_line(line: impl std::fmt::Display) {
    use std::io::Write as _;
    writeln!(std::io::stderr().lock(), "{line}").ok();
}

/// The `k` highest-scored entries of `scored`: score descending, ties by the
/// lower key (record position or matrix row), so every ranking is deterministic.
pub fn top_scored(mut scored: Vec<(usize, f32)>, k: usize) -> Vec<(usize, f32)> {
    let keep = k.min(scored.len());
    if keep == 0 {
        return Vec::new();
    }
    let by_rank = |a: &(usize, f32), b: &(usize, f32)| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0));
    scored.select_nth_unstable_by(keep - 1, by_rank);
    scored.truncate(keep);
    scored.sort_by(by_rank);
    scored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_filter_uses_the_configured_directives_or_the_default() {
        let shown =
            |default: &str, configured: Option<&str>| log_filter(default, configured).to_string();
        assert_eq!(shown("error", None), "error");
        assert_eq!(shown("error", Some("debug")), "debug");
        assert_eq!(shown("info", Some("knot_lite=trace")), "knot_lite=trace");
        assert_eq!(shown("info", Some("knot_lite=loud")), "info");
    }

    /// A writer into a shared buffer, to read what the subscriber wrote.
    #[derive(Clone, Default)]
    struct Captured(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for Captured {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("buffer").extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Captured {
        fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().expect("buffer")).into_owned()
        }
    }

    #[test]
    fn dropping_the_guard_turns_logging_off_at_every_level() {
        let out = Captured::default();
        let writer = out.clone();
        let (subscriber, guard) = log_subscriber("error", Some("trace"), move || writer.clone());
        tracing::subscriber::with_default(subscriber, || {
            tracing::trace!(target: "ort::lifetime", "before at trace");
            tracing::error!("before at error");
            drop(guard);
            tracing::trace!(target: "ort::lifetime", "after at trace");
            tracing::error!("after at error");
        });
        let text = out.text();
        assert!(text.contains("before at trace"), "{text}");
        assert!(text.contains("before at error"), "{text}");
        assert!(!text.contains("after"), "{text}");
    }

    /// Production code writes to stdout and stderr only through
    /// `cli_tools::deliver` and `stderr_line` (#50): the printing macros panic
    /// once the reader has gone away. Tests and the measurement gates may print.
    #[test]
    fn no_production_code_uses_a_printing_macro() {
        const MACROS: [&str; 5] = ["print!(", "println!(", "eprint!(", "eprintln!(", "dbg!("];
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut offenders = Vec::new();
        for path in rust_files(&src, &src.join("measure")) {
            let text = std::fs::read_to_string(&path).expect("read");
            let production = text.split("\n#[cfg(test)]\nmod tests").next().unwrap_or("");
            offenders.extend(
                production
                    .lines()
                    .enumerate()
                    .filter(|(_, line)| MACROS.iter().any(|m| line.contains(m)))
                    .map(|(n, line)| format!("{}:{}: {}", path.display(), n + 1, line.trim())),
            );
        }
        assert!(offenders.is_empty(), "{offenders:#?}");
    }

    /// Every `.rs` file under `dir`, except under `skip`.
    fn rust_files(dir: &std::path::Path, skip: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut files = Vec::new();
        for entry in std::fs::read_dir(dir).expect("read_dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() && path != skip {
                files.extend(rust_files(&path, skip));
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                files.push(path);
            }
        }
        files
    }

    #[test]
    fn top_scored_orders_by_score_then_key() {
        let scored = vec![(4, 0.5), (1, 0.9), (3, 0.5), (2, 0.1)];
        assert_eq!(
            top_scored(scored.clone(), 3),
            vec![(1, 0.9), (3, 0.5), (4, 0.5)]
        );
        assert_eq!(top_scored(scored.clone(), 10).len(), 4);
        assert!(top_scored(scored, 0).is_empty());
    }
}

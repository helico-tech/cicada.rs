//! The filter of the logs: the directives of `RUST_LOG` with a cap on bollard, which logs Docker request bodies
//! (secret environment included) at `debug`.

use tracing::level_filters::LevelFilter;
use tracing::subscriber::Interest;
use tracing::{Level, Metadata, Subscriber};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::{FilterExt, ParseError};
use tracing_subscriber::layer::{Context, Filter};
use tracing_subscriber::prelude::*;
use tracing_subscriber::registry::LookupSpan;

/// The directives when `RUST_LOG` is missing, blank or does not parse.
const DEFAULT_DIRECTIVES: &str = "info,sqlx=warn";

/// The logging of `dev`, `serve` and `worker`: `tracing` to standard output, filtered by [`run_filter`] with the host's
/// directives of `App::log_default`, with colours only on a terminal; nothing when the process has logging already.
/// `try_init` also forwards the records of the `log` crate, through which bollard logs.
pub(crate) fn init(host: Option<&str>) {
    let ansi = std::io::IsTerminal::is_terminal(&std::io::stdout());
    let filter = run_filter(std::env::var("RUST_LOG").ok().as_deref(), host);
    let _ = tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_ansi(ansi).with_filter(filter))
        .try_init();
}

/// [`log_filter`] of `rust_log`; when it is missing, blank or does not parse, of the `host`'s directives, and when those
/// are missing, blank or do not parse, of the default directives. Blank directives parse into a filter that lets nothing
/// through, so they count as missing.
fn run_filter<'d, S>(rust_log: Option<&'d str>, host: Option<&'d str>) -> impl Filter<S> + Send + Sync + 'static
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    [rust_log, host]
        .into_iter()
        .flatten()
        .filter(|directives| !directives.trim().is_empty())
        .find_map(|directives| log_filter(directives).ok())
        .unwrap_or_else(|| log_filter(DEFAULT_DIRECTIVES).expect("the default directives parse"))
}

/// Checks the host's directives of `App::log_default`: an error names the method and quotes them.
pub(crate) fn check_host_directives(directives: &str) -> Result<(), String> {
    log_filter::<tracing_subscriber::Registry>(directives)
        .map(drop)
        .map_err(|e| format!("App::log_default: the directives \"{directives}\" do not parse: {e}"))
}

/// The filter of a layer that writes logs: the [`EnvFilter`] of `directives` (the syntax of `RUST_LOG`, such as
/// `info,sqlx=warn`), with a cap that never lets an event or span of the target `bollard` or `bollard::…` through below
/// `info`. bollard, the Docker client of `cicada-containers`, logs its request bodies at `debug`, and those hold the
/// `secret_env` of a container.
///
/// The cap cannot be lifted: `bollard=debug`, `bollard::docker=trace` or a span directive such as `[run]=debug` leave
/// it in place. The logging of [`crate::App::run`] uses this filter. A host that installs its own subscriber puts it on
/// each layer that writes: a layer without it writes what its own filter lets through.
///
/// ```
/// use tracing_subscriber::prelude::*;
///
/// # fn main() -> Result<(), tracing_subscriber::filter::ParseError> {
/// tracing_subscriber::registry()
///     .with(tracing_subscriber::fmt::layer().with_filter(cicada_app::log_filter("debug")?))
///     .init();
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// A directive that does not parse.
pub fn log_filter<S>(directives: &str) -> Result<impl Filter<S> + Send + Sync + 'static, ParseError>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    Ok(BollardCap.and(EnvFilter::try_new(directives)?))
}

/// Refuses what bollard logs below `info`; lets everything else through, so that the hint of the filter it is combined
/// with stays.
struct BollardCap;

impl BollardCap {
    fn allows(meta: &Metadata<'_>) -> bool {
        let target = meta.target();
        let bollard = target.strip_prefix("bollard").is_some_and(|rest| rest.is_empty() || rest.starts_with("::"));
        !bollard || *meta.level() <= Level::INFO
    }
}

impl<S> Filter<S> for BollardCap {
    fn enabled(&self, meta: &Metadata<'_>, _: &Context<'_, S>) -> bool {
        Self::allows(meta)
    }

    fn callsite_enabled(&self, meta: &'static Metadata<'static>) -> Interest {
        if Self::allows(meta) { Interest::always() } else { Interest::never() }
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(LevelFilter::TRACE)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tracing::{Event, Level};
    use tracing_log::NormalizeEvent;
    use tracing_subscriber::layer::{Context, Layer, SubscriberExt};

    use super::*;

    /// What reached the layer: target and level of each event.
    #[derive(Clone, Default)]
    struct Recorder(Arc<Mutex<Vec<(String, Level)>>>);

    impl<S: Subscriber> Layer<S> for Recorder {
        fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
            let normalized = event.normalized_metadata();
            let meta = normalized.as_ref().unwrap_or_else(|| event.metadata());
            self.0.lock().unwrap().push((meta.target().to_owned(), *meta.level()));
        }
    }

    /// The events `emit` sends that reach a layer filtered by `log_filter(directives)`.
    fn reaching(directives: &str, emit: impl FnOnce()) -> Vec<(String, Level)> {
        reaching_through(log_filter(directives).unwrap(), emit)
    }

    /// The events `emit` sends that reach a layer filtered by `filter`.
    fn reaching_through(
        filter: impl Filter<tracing_subscriber::Registry> + Send + Sync + 'static,
        emit: impl FnOnce(),
    ) -> Vec<(String, Level)> {
        let recorder = Recorder::default();
        let subscriber = tracing_subscriber::registry().with(recorder.clone().with_filter(filter));
        tracing::subscriber::with_default(subscriber, emit);
        recorder.0.lock().unwrap().clone()
    }

    fn event(target: &str, level: Level) -> (String, Level) {
        (target.to_owned(), level)
    }

    #[test]
    fn debug_everywhere_but_bollard() {
        let got = reaching("debug", || {
            tracing::debug!(target: "cicada", "kept");
            tracing::info!(target: "bollard", "kept");
            tracing::debug!(target: "bollard", "body");
            tracing::debug!(target: "bollard::docker", "body");
            tracing::debug!(target: "bollardx", "kept");
        });
        assert_eq!(
            got,
            [event("cicada", Level::DEBUG), event("bollard", Level::INFO), event("bollardx", Level::DEBUG)]
        );
    }

    #[test]
    fn directives_that_ask_for_bollard_leave_the_cap() {
        let got = reaching("trace,bollard=trace,bollard::docker=trace", || {
            tracing::info!(target: "bollard::docker", "kept");
            tracing::debug!(target: "bollard", "body");
            tracing::trace!(target: "bollard", "body");
            tracing::debug!(target: "bollard::docker", "body");
            tracing::trace!(target: "bollard::docker", "body");
            tracing::trace!(target: "cicada", "kept");
        });
        assert_eq!(got, [event("bollard::docker", Level::INFO), event("cicada", Level::TRACE)]);
    }

    #[test]
    fn a_span_directive_leaves_the_cap() {
        let got = reaching("[s]=trace", || {
            tracing::info_span!("s").in_scope(|| {
                tracing::debug!(target: "cicada", "kept");
                tracing::debug!(target: "bollard", "body");
                tracing::trace!(target: "bollard::docker", "body");
            });
        });
        assert_eq!(got, [event("cicada", Level::DEBUG)]);
    }

    #[test]
    fn a_bad_directive_is_an_error() {
        assert!(log_filter::<tracing_subscriber::Registry>("cicada=loud").is_err());
    }

    #[test]
    fn records_of_the_log_crate_are_capped() {
        let record = |level| {
            tracing_log::format_trace(
                &log::Record::builder().target("bollard::docker").level(level).args(format_args!("body")).build(),
            )
            .unwrap();
        };
        let got = reaching("debug", || {
            record(log::Level::Debug);
            record(log::Level::Info);
        });
        assert_eq!(got, [event("bollard::docker", Level::INFO)]);
    }

    #[test]
    fn the_logging_of_run_caps_bollard() {
        let emit = || {
            tracing::debug!(target: "bollard", "body");
            tracing::info!(target: "bollard", "kept");
            tracing::debug!(target: "cicada", "debug only");
        };
        let debug = reaching_through(run_filter(Some("debug"), None), emit);
        assert_eq!(debug, [event("bollard", Level::INFO), event("cicada", Level::DEBUG)]);
        let unparsed = reaching_through(run_filter(Some("cicada=loud"), None), emit);
        assert_eq!(unparsed, [event("bollard", Level::INFO)]);
        let missing = reaching_through(run_filter(None, None), emit);
        assert_eq!(missing, [event("bollard", Level::INFO)]);
    }

    /// app, Scenarios: The host's default. RUST_LOG wins. A RUST_LOG that does not parse. A blank RUST_LOG. A blank
    /// RUST_LOG without the host's directives. Blank directives of the host.
    #[test]
    fn the_run_filter_takes_rust_log_else_the_host_s_directives_else_the_default() {
        let emit = || {
            tracing::debug!(target: "myapp", "debug");
            tracing::info!(target: "myapp", "info");
            tracing::debug!(target: "bollard", "body");
            tracing::debug!(target: "cicada", "debug");
        };
        let host = Some("info,myapp=debug,bollard=debug");
        let own = reaching_through(run_filter(None, host), emit);
        assert_eq!(own, [event("myapp", Level::DEBUG), event("myapp", Level::INFO)], "bollard stays capped");
        assert!(reaching_through(run_filter(Some("warn"), host), emit).is_empty(), "RUST_LOG wins");
        let unparsed = reaching_through(run_filter(Some("myapp=loud"), host), emit);
        assert_eq!(unparsed, own, "a RUST_LOG that does not parse leaves the host's");
        let bad_host = reaching_through(run_filter(None, Some("myapp=loud")), emit);
        assert_eq!(bad_host, [event("myapp", Level::INFO)], "then the default");
        for blank in ["", "  "] {
            assert_eq!(
                reaching_through(run_filter(Some(blank), host), emit),
                own,
                "a blank RUST_LOG leaves the host's"
            );
            let default = reaching_through(run_filter(Some(blank), None), emit);
            assert_eq!(default, [event("myapp", Level::INFO)], "without the host's, the default");
            let blank_host = reaching_through(run_filter(None, Some(blank)), emit);
            assert_eq!(blank_host, [event("myapp", Level::INFO)], "blank directives of the host count as none");
        }
        assert!(check_host_directives("info,myapp=debug").is_ok());
        let error = check_host_directives("myapp=loud").unwrap_err();
        assert!(error.starts_with("App::log_default: ") && error.contains("\"myapp=loud\""), "{error}");
    }
}

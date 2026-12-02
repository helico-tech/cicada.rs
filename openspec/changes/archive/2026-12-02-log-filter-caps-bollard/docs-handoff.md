# Docs handoff for log-filter-caps-bollard

Version: 0.29.4. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

The logging of `serve` and `worker` (`App::run`) never writes an event or span of the target `bollard` or `bollard::…`
below `info`, whatever `RUST_LOG` says: `RUST_LOG=debug`, `bollard=debug`, `bollard::docker=trace` and span directives
such as `[run]=debug` all leave the cap in place. bollard logs Docker request bodies, `secret_env` of a container
included, at `debug`, also through the `log` crate; those lines are now dropped. A target such as `bollardx` is not
capped. `RUST_LOG` that is missing or does not parse still means `info,sqlx=warn`; the output is otherwise unchanged.

New public item: `cicada_app::log_filter(directives: &str) -> Result<impl Filter<S> + Send + Sync + 'static,
tracing_subscriber::filter::ParseError>`, the per-layer filter `App::run` uses: the `EnvFilter` of the directives with
the cap. A host with its own subscriber puts it on each layer that writes. The rustdoc of `App::run` names the cap; the
rustdoc of `log_filter` has the example below as a doctest.

Tests: `debug_everywhere_but_bollard`, `directives_that_ask_for_bollard_leave_the_cap`, `a_span_directive_leaves_the_cap`,
`a_bad_directive_is_an_error`, `records_of_the_log_crate_are_capped` and `the_logging_of_run_caps_bollard` in
`crates/cicada-app/src/logging.rs`.

## 1. The cap in the containers guide

**Where.** `docs/guide/containers.md`, `Keep secrets out of logs.` (about line 59).
**Text.** bollard logs request bodies, secret environment included, at `debug` under the target `bollard`. From 0.29.4
the logging of `App::run` (`serve`, `worker`) caps that target at `info`, whatever `RUST_LOG` says, so `RUST_LOG=debug`
is safe. A host that installs its own `tracing` subscriber puts `cicada_app::log_filter` on each layer that writes:

```rust
use tracing_subscriber::prelude::*;

tracing_subscriber::registry()
    .with(tracing_subscriber::fmt::layer().with_filter(cicada_app::log_filter("debug")?))
    .init();
```

(The doctest of `log_filter` in `crates/cicada-app/src/logging.rs`; a guide block needs the `?` wrapped as there.) The
backend itself logs nothing, … (rest unchanged).
**Caveats.** The cap is per layer: a layer of the host without `log_filter` writes what its own filter lets through,
`bollard=debug` included. The cap cannot be lifted. Secrets inside bollard's `info` and higher lines are not redacted
(none are known). Before 0.29.4, keep `bollard=info` in `RUST_LOG` by hand.

## 2. The app guide's logging line

**Where.** `docs/guide/app.md`, "Logs use `tracing` on stdout, with `RUST_LOG`" (about line 156).
**Text.** Add: `RUST_LOG` that does not parse also means the default, and the target `bollard` never logs below `info`
(it would write container secrets); `cicada_app::log_filter` is that filter for a host's own subscriber.

## 3. Operations

**Where.** `docs/operations.md`, "Keep the log target `bollard` at `info` or above" (about line 215), and `### Logs`
(about line 317).
**Text.** Line 215: the logging of `App` caps `bollard` at `info` from 0.29.4; an embedded host with its own subscriber
uses `cicada_app::log_filter` on each layer that writes. `### Logs`: name `cicada_app::log_filter` as the filter to use
in an embedded host's subscriber, as it accepts the syntax of `RUST_LOG` and caps `bollard`.
**Caveats.** As in 1.

## Blocking

None.

## Status

All text above is proposed; no protected prose was edited. Checks that pass: `cargo fmt --all --check`, `cargo clippy
-p cicada-app --all-targets --all-features -- -D warnings`, `cargo test -p cicada-app --all-features` (with
PostgreSQL), `cargo test -p cicada-examples --doc`, `--test docs` and `--test skill`, `cargo deny check advisories`, the
E2E class `SampleExecutorTest` (7 passed) and `openspec validate log-filter-caps-bollard --strict`.

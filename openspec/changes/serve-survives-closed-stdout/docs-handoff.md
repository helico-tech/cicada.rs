# Docs handoff for serve-survives-closed-stdout

Version: 0.29.3. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`serve` with a closed stdout keeps serving. Before, a failed write or flush of `Listening on http://<address>` (for
example `myapp serve | head -1`, a log shipper that restarts, a closed terminal) stopped the node with
`cannot write to the output` and exit code 1. Now `serve` logs one warning through `tracing`,
`cannot write "Listening on" to the output: <error>`, and goes on serving; it still stops with exit code 0 on SIGTERM.
The line is unchanged when stdout works. No public API change; the rustdoc of `App::run_with` says a failed write of
the line is logged and ignored.

Tests: `serve_goes_on_serving_when_the_write_of_listening_on_fails` (`crates/cicada-app/tests/tasks.rs`),
`a_failed_write_of_listening_on_is_logged_as_a_warning` (`crates/cicada-app/tests/output_logs.rs`) and
`the_binary_with_a_closed_stdout_serves_and_stops_on_sigterm_with_exit_code_0`
(`sample-service/tests/sample_service.rs`).

## 1. A closed stdout does not stop `serve`

**Where.** `docs/guide/app.md`, next to "Logs use `tracing` on stdout, with `RUST_LOG`" (the paragraph after the
table of node settings, about line 156).
**Text.** `serve` writes `Listening on http://<address>` to stdout once it takes requests. When stdout is closed (a
`| head -1`, a log shipper that restarts, a closed terminal), that line and the log lines written to stdout are
dropped, a warning `cannot write "Listening on" to the output` is logged, and the node goes on serving; it still stops
with exit code 0 on SIGTERM. (From 0.29.3; before, the node stopped with `cannot write to the output` and exit code 1.)
**Caveats.** The warning goes through the host's subscriber: when that writes to the same closed stdout, the warning is
dropped too, and tracing-subscriber reports its own failed writes on stderr. Help and `--version` still fail on a write
error, as one-shot commands.

## Blocking

None.

## Status

`cargo fmt --all --check`, `cargo clippy -p cicada-app -p cicada-sample-service --all-targets --all-features -- -D
warnings`, `cargo test -p cicada-app --all-features`, `cargo test -p cicada-sample-service`, `cargo test -p
cicada-examples --test docs`, the E2E class `SampleExecutorTest` (7 passed) and `openspec validate
serve-survives-closed-stdout --strict` pass. All text above is proposed; no protected prose was edited, and none is
written yet.

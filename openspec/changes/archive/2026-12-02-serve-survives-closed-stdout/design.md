# Design

`serve` writes `Listening on http://<address>` to `out` (stdout in `App::run`) after the bind and the start, and today
a failed write or flush stops the node with `cannot write to the output`. A node whose stdout closed (`| head -1`, a log
shipper that restarts, a closed terminal) should keep serving. The owner said yes to building this on my picks
(2026-12-02, P1); Factory reported it.

## Decisions

1. **A failed write or flush of `Listening on` is a warning, not an error.** `serve` logs
   `tracing::warn!("cannot write \"Listening on\" to the output: {e}")` once and goes on to serve; the `Serving the HTTP
   API on {address}` info line follows as before. Who reads the line can no longer read it, so nobody loses it. Not
   taken: keep failing (the reported fault); retry the write (a closed pipe stays closed).
2. **The warning goes through tracing only.** When the host's subscriber writes to the same closed stdout, the line is
   dropped, as every log line already is; tracing-subscriber says so on stderr itself. Not taken: an extra `eprintln!`
   (`run_with` promises no output beyond `out`; a second channel for one line).
3. **No other write.** `Listening on` is the only write to `out` in `serve` (`node.rs`); `worker` writes nothing to it.
   Help and version still fail on a write error, as a one-shot command should.
4. **Stop on SIGTERM with a closed stdout is tested, not changed.** The report of a node that ignored SIGTERM could
   not be reproduced, and the stop path does not touch `out`. A process test of the sample binary with its stdout
   closed at once proves it answers and ends with exit code 0 on SIGTERM. If that test hangs, the builder reports it
   as a design question instead of working around it.

## Code

`node.rs`, `serve`: the `if let Err(e) = written` branch logs the warning instead of `stop_all` and the error. The
rustdoc of `App::run_with` keeps "writes `Listening on` there" and adds that a failed write is logged and ignored.

## Tests

- `crates/cicada-app/tests/tasks.rs`: `a_failed_write_of_listening_on_stops_the_tasks` becomes a test that `serve`
  with the `Broken` output keeps serving: a function of `App::http_with` records the bound address, `GET /ready`
  answers `200`, the task has not seen `Stopping`, and the shutdown future ends the command with `Ok`.
- The warning: a log-capturing test binary of its own, as `tests/token_logs.rs` (tracing caches whether a line is
  wanted per process), runs `serve` with the `Broken` output and finds the warning in the captured log.
- `sample-service/tests/sample_service.rs`: the sample binary with `RUST_LOG=info` and `--listen` on a free port
  picked by the test. Its stdout is the writer of a `std::io::pipe()` whose reader is dropped before the spawn, so the
  first write always fails (dropping the read end after the spawn races the write). Its stderr goes to a file, so the
  subscriber's own error lines cannot fill a pipe and block the child. `GET /ready` answers `200` (polled with a
  deadline), and `kill -TERM` ends it with exit code 0 within a deadline.

## Docs this breaks

None. The handoff asks the docs session to add, next to "Logs use `tracing` on stdout" in `docs/guide/app.md`
(about line 156), that `serve` writes `Listening on http://<address>` to stdout, and that when stdout is closed the
line and the logs are dropped, a warning is logged, and the node goes on serving.

## Review

Design review 1: ready, no blocking findings. Taken: the pipe closed before the spawn, stderr to a file, a test of the
warning, the place in the guide. Note 5 (needs `App::http_with`): `serve-listen-context` has landed.

Code review 1: the scenario "The server fails after the tasks started" is dropped. Its only test was the failed write
of `Listening on`, and axum 0.8's `serve(..).with_graceful_shutdown(..)` never errors, so no test can reach it. OpenSpec
refuses a MODIFIED block that drops a scenario, so the spec delta removes "An early end of a task stops the node" and
adds it back, with the same text and its two other scenarios, as "A task that ends early stops the node".

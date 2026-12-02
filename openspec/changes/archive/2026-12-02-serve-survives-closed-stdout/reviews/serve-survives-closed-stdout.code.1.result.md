Verdict: fix needed

## Blocking

1. `openspec/changes/serve-survives-closed-stdout/specs/app/spec.md:25-28`: the scenario "The server fails after the
   tasks started" is in the change's spec delta (MODIFIED) and has no test. Its only test was
   `a_failed_write_of_listening_on_stops_the_tasks`, which this change replaces. To see it: `git grep -n "server fails"
   93b77d78 -- crates sample-service` finds nothing. The builder named this as open. A test through the real server is
   hardly possible: axum 0.8.9 says `serve(..).with_graceful_shutdown(..)` "will never error"
   (`axum-0.8.9/src/serve/mod.rs:149`), so the `Err` branch of `serve_and_close` cannot be reached. "Fixed" means one
   of two things. (a) Drop the scenario from the MODIFIED requirement. The requirement's sentence "every path ...
   SHALL stop them before the store closes" is still proven by "A task panics" and "A task returns early". This is a
   spec change, so the change loop agrees to it first. (b) Add a test named for the scenario. (a) is simpler and true
   to the code.

## Notes

1. `crates/cicada-app/tests/tasks.rs:216`: if `serve` ended early, the test only fails at the `eventually` timeout. A
   check of `node.is_finished()` inside the poll would show the error sooner. Optional.
2. The code change (`node.rs:355-360`), the `run_with` rustdoc, the CHANGELOG Fixed entry and `docs-handoff.md` match
   the design and the code. The handoff's caveats are true: tracing-subscriber reports its own failed writes on stderr,
   and help and `--version` still fail on a write error.
3. The version is 0.29.3 in `Cargo.toml`, both skills and `.claude-plugin/plugin.json`. No protected docs were
   edited. No migration and no public API change. All 5 tasks are ticked and their work is in the diff.
4. The process test closes the pipe before the spawn and sends stderr to a file, as the design asks. `std::io::pipe`
   fits the MSRV (1.94).

## Not checked

I ran no tests. I relied on the builder's report: fmt, clippy, the `cicada-app` and sample-service tests, the docs
test, E2E `SampleExecutorTest` and openspec validate. I did not run the workspace build or the gate. I did not check
behaviour on non-unix systems.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

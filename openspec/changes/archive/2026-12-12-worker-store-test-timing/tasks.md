# Tasks

Fast lane: tests only. Version: none of its own (it rides with the next batch; no changelog entry unless the cause is
in `cicada-app`, which then is no fast-lane change: stop and report).

- [x] 1. **Find the cause.** Make `a_worker_on_the_store_does_not_read_the_config_file` slow or failing under load
  (for example the file's tests in a loop while `cargo test --workspace` runs, or a CPU hog), and find what holds the
  registration back for seconds. Write what you found in your report.
- [x] 2. **Fix it in the tests.** Change the test, and any test of `crates/cicada-app/tests/worker_http.rs` that polls a
  SQLite file the same way, so the cause is gone; the time limit stays. Verify: the file's tests pass 20 times in a row
  under the same load.
- [x] 3. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada-app
  --all-targets`; `cargo test -p cicada-app`; commit.

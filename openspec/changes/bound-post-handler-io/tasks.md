# Tasks

Normal lane. Version 0.40.2. Follow the design and both spec deltas.

- [x] 1. Move PostgreSQL connection discard to the open transaction's Drop path before adding
  timeouts. Test cancellation after a write before COMMIT with a one-slot pool, reuse it and
  verify rollback from a separate connection. Include BEGIN protection and clean reuse. Run
  PostgreSQL transaction, cancellation and notification tests with CICADA_PG_URL set.
- [x] 2. Establish the SQLite settlement guard before BEGIN and release interrupted writers even
  with no hints. Test setup, pre-COMMIT and uncertain phases with a second file handle and no
  later write through the cancelled one. Test a writer without hints as well.
  Verify resync ordering and close with the SQLite tests.
- [x] 3. Bound reads and retries by one window for all typed creates. Add paused-time cases in
  the after-handler and remote worker tests for a slow lookup following an earlier one, exhausted
  backoff without a late attempt, recovery and a retry policy that must not rerun this handler.
  Verify the previous unavailable error and the Node cause survive, with no partial effects.
- [x] 4. Bound local commit calls and backoff through a definite rejection's fallback. Exercise
  loss of acknowledgement, wake for possible sends, no false observer end, a stalled first or
  fallback commit and recovery after expiry. Retain the keeper-failure tests.
  Test a local claim-limit backoff to the lease deadline without a keeper. Expect no second
  attempt or observer calls.
  Run the remote completion and cancellation cases to check boundaries shared by the executor.
- [x] 5. Prove a submitted late commit is still fenced after another claim in the existing stale
  commit regression. Keep the assertions and the test name. Verify cancellation of SQLite and
  PostgreSQL writes with the existing driver tests under both features and PostgreSQL enabled.
- [x] 6. Update version files as necessary, CHANGELOG and docs-handoff.md. Verify with
  `cargo fmt --all --check`, `cargo clippy -p cicada --all-targets --all-features -- -D warnings`,
  `cargo test -p cicada --all-features` with PostgreSQL, `cargo test -p cicada-examples --test docs`
  and `openspec validate bound-post-handler-io --strict`. The batch gate owns workspace checks.

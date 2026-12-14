# Tasks

Normal lane. Version 0.40.2. Follow the design and spec.

- [x] 1. Count failures across preliminary transcript lookups. Test an ended run with no transcript
  file and only log reads failing, recovery after five, failure after six and 31 seconds of backoff,
  and one sanitized HTTP failed event with no end. Ignore SSE keep-alive comments in that assertion.
- [ ] 2. Keep the count on initial cursor reads and empty preparatory pages. Test unavailable opens,
  a successful open that breaks before a line following five errors, and recovery after real progress.
  Verify terminal error frees a follow slot with the raw stream still held, and rechecking an ended
  run preserves events. Run `cargo test -p cicada-agents --test transcript` with paused-time cases.
- [ ] 3. Clarify error counting in rustdoc and docs-handoff.md for `docs/guide/agents.md`,
  Reading a transcript, including an empty stored-only poll. Update version files, OpenAPI version
  and CHANGELOG. Verify `cargo fmt --all --check`, `cargo clippy -p cicada-agents --all-targets
  --all-features -- -D warnings`, `cargo test -p cicada-agents --all-features`, OpenAPI drift,
  `cargo test -p cicada-examples --test skill` and `openspec validate transcript-retry-progress --strict`.
  The batch gate owns workspace checks.

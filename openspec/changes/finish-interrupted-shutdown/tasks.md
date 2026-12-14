# Tasks

Normal lane. Version 0.40.2. Follow the design and both spec deltas.

- [x] 1. Give the started node one owned shutdown and a completion shared by all callers.
  Keep New and start serialization intact. In paused-time runtime tests drop the only waiter and
  check cleanup with no new waiter, including row removal beyond a heartbeat interval and projection
  shutdown. Also check a second zero-grace stop cannot shorten the original grace.
- [x] 2. Give the worker the same ownership rule for polling and manual batches, preserving its
  first error, stopped signal and source lifetime. Test a dropped waiter in New with manual work,
  concurrent waiters and late waits on paused time. Run the existing remote worker and shutdown
  tests, including automatic stop, cancellation, handler-end and uncooperative work.
- [x] 3. Update version files, generated OpenAPI version, CHANGELOG and docs-handoff.md per the
  builder brief. Verify with `cargo fmt --all --check`, `cargo clippy -p cicada --all-targets
  --all-features -- -D warnings`, `cargo test -p cicada --all-features` with PostgreSQL, the
  OpenAPI drift check, `cargo test -p cicada-examples --test skill` and
  `openspec validate finish-interrupted-shutdown --strict`. The batch gate owns workspace checks.

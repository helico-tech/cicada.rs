# Tasks

Normal lane. Version: the batch's unreleased version (`python3 scripts/status.py`'s `release:` line names it; add to its
section). Follow `design.md`; the spec is `specs/projections-http`. Builds on `app-projections` and `projection-api`,
which must be on `main` first. "An operator removes the projection" needs `projection-remove`'s removal: test it with
the store's own removal if `projection-remove` is not on `main` yet.

- [ ] 1. **The hub and the hints.** Decisions 1 and 2: a hub per declared projection, `changes()` giving
  `ProjectionChanges` of `#[non_exhaustive]` `ProjectionChange`, `changed` after a `Replaced` of the served version, a
  deleted source whatever the version, a failing actor dropped by a full scan; `resync` first, when a scan finds the
  served version or its completeness changed, after the feed's `Resync` and after a store error, to a reader that
  lags. The module rustdoc of
  `crates/cicada/src/projection/runner.rs` names the fourth time a scan runs, after a retry fixed the last failing
  actor (`app-projections`' code review 2). Verify: "A change after the write", "A deleted source", "A version that builds beside the served one", "A
  stale result", "A first build", "Another node completes the version", "Another version becomes the served one",
  "Another node writes a failing actor", "An operator removes the projection", "A store error".
- [ ] 2. **Streams that end, and tests.** Decision 3: a runner stopped by a newer version sends `resync` and ends its
  streams; streams end when the node stops; an empty stream while no runner runs; `TestActors`' scans publish to the
  hub, with the rustdoc on deleted sources. Verify: "A newer version takes over", "No runner", "Hints in a test", "The
  node stops".
- [ ] 3. **The route and the client.** Decision 4: `GET /projections/{name}/changes` on both routers with the
  `operator` scope, the 404, the events and keep-alive of `GET /changes`; the route table and the "Change hints"
  paragraph in `crates/cicada-axum/src/lib.rs`; `docs/openapi.json` (`CICADA_UPDATE_OPENAPI=true`);
  `ActorClient::projection_changes` with `cicada_client::ProjectionChange` and `None` for `no-such-projection`.
  Verify: "A name the node does not declare", and the client against the route in-process.
- [ ] 4. **Changelog, handoff and finishing checks.** An `Added` entry. `docs-handoff.md` as the Breakage section says.
  `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test --workspace`;
  `cargo test -p cicada-examples --test docs` and `--test skill`; `openspec validate projection-changes --strict`. The
  HTTP crates change: the batch gate's E2E class is `ClusterApiTest`. Commit.

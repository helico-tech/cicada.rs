# Tasks

Normal lane. Version: the one the change loop gives you (builder.md, Version). Follow `design.md` and ADR 0084; the
spec is `specs/worker-view/spec.md`.

- [x] 1. **The table.** Migration 9 adds `workers` on SQLite and PostgreSQL (appended, never edited); the private
  backend trait gets `record_worker` and `list_workers`, with the in-memory store too, and the pruning rule (a day,
  sparing owners with a valid lease). Verify: conformance tests in `crates/cicada/src/tests/conformance` on every
  backend (`CICADA_PG_URL=… cargo test -p cicada`).
- [x] 2. **Recording from the lease path.** In `lease_turns`, after the contract check and after the claim: reserve the
  slot, write, restore the slot on a failed write, log a failed write and never fail the lease (decisions on the
  throttle and its timing). Verify: runtime tests on virtual time for each scenario, the failing backend of
  `crates/cicada/src/tests/runtime/lease.rs` (`Faulty`) and two concurrent requests included; `cargo test -p cicada`.
- [x] 3. **Reading it.** `ActorSystem::workers()`, `GET /workers` on both routers and `ActorClient::workers()`, with the
  status rule (alive also while holding a lease) and its own rustdoc; `CICADA_UPDATE_OPENAPI=true` regenerates
  `docs/openapi.json`. Verify: `cargo test -p cicada-axum -p cicada-client`.
- [ ] 4. **Changelog, handoff, ADR.** An Added line under the unreleased heading (the route, the client call, migration
  9); `docs-handoff.md` with the design's "Docs this breaks" list; ADR 0084 stays Proposed (the change loop sets it
  Accepted at landing). No edit to `README.md`, `AGENTS.md` or the handwritten docs. Verify:
  `cargo test -p cicada-examples --test docs`.
- [ ] 5. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada -p cicada-axum
  -p cicada-client --all-targets --all-features -- -D warnings`; `cargo test -p cicada --all-features` with
  PostgreSQL; `cargo test -p cicada-axum -p cicada-client`; the E2E class for remote workers
  (`CICADA_E2E=1 CICADA_E2E_ONLY=<the workers class, see e2e/README.md>`); `openspec validate worker-view --strict`;
  commit.

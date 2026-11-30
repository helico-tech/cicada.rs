# Tasks

Normal lane. Version: 0.29.0, set as builder.md (Version) says. Follow `design.md` and ADR 0086; the
spec is `specs/app/spec.md`. Built first of three grouped siblings (ADR 0083), then `server-token-scopes` and
`http-actor-system`.

- [x] 1. **The trait, its results and its error.** `ActorApi` (object-safe, `async_trait`, `Send + Sync`) in
  `cicada::runtime`, re-exported at the root, with the six calls of decision 2; `SendReceipt` (derives of decision 3);
  `ActorApiError`, `#[non_exhaustive]`, each kind defined in rustdoc by what failed (decision 4); the typed `create`,
  `create_with`, `send` and `send_with` as inherent methods of `dyn ActorApi + '_` (decision 5). Verify:
  `cargo test -p cicada --lib` and `cargo doc -p cicada --no-deps` without warnings.
- [x] 2. **The store's implementation.** `impl ActorApi for ActorSystem` with the mapping of decision 4 (`Duplicate`
  is `Ok` with `duplicate: true`, `Exists` is `Ok(false)`, corrupt data and `OpError::Start` are `Fatal`). Verify: new
  `crates/cicada/tests/actor_api.rs` on virtual time with `TestActors`, through `&dyn ActorApi`, every case of the
  design's Tests (create twice, duplicate receipt, each `NoSuchType`, `NoSuchInstance` and `Invalid` case, watch twice,
  `hosted_types`, `node_id`, `store_node`, a closed `MemoryStore` is `Unavailable`, a contract conflict is `Fatal`); in
  `crates/cicada/src/tests/sqlite` the corrupt row (`'{not json'`) is `Fatal`, and a unit test maps each `OpError`.
- [ ] 3. **Hooks and tasks take `Arc<dyn ActorApi>`.** `App::on_start` and `App::task` (decision 6), `App::http` keeps
  `&ActorSystem`; fix `App::task`'s rustdoc example; rewrite the HTTP refusal message (decision 7, exit code 2
  unchanged); `sample-service`'s `start` uses the trait. Verify: `cargo test -p cicada-app --all-features` (an
  `on_start` that creates through the trait, a task that reads through `store_node()`, the refusal tests);
  `cargo test -p cicada-sample-service`.
- [ ] 4. **Changelog, handoff, ADR.** A BREAKING line under `## 0.29.0 — unreleased` (hooks take `Arc<dyn ActorApi>`, refusals
  are errors, store-only calls through `store_node()`); `docs-handoff.md` from the design's "Docs this breaks" (two
  doc blocks break: the docs session fixes them before landing); ADR 0086 stays Proposed. No edit to `README.md`,
  `AGENTS.md` or the handwritten docs. Verify: `cargo test -p cicada-examples --doc` names exactly the two blocks the
  design lists, nothing else.
- [ ] 5. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada -p cicada-app
  -p cicada-sample-service --all-targets --all-features -- -D warnings`; `cargo test -p cicada --all-features` with
  PostgreSQL; `cargo test -p cicada-app --all-features`; the sample-service E2E class
  (`CICADA_E2E=1 CICADA_E2E_ONLY=<its class, see e2e/README.md>`); `openspec validate actor-system-trait --strict`;
  commit.

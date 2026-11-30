# Tasks

Normal lane. Version: 0.29.1, set as builder.md (Version) says. Follow `design.md`; the spec is
`specs/management-api/spec.md`. No ADR.

- [ ] 1. **Problem types.** `cicada::api::problem_types` from one private `macro_rules!` list that defines each constant
  with its doc comment and `pub const ALL` (decision 4). Verify: `cargo test -p cicada --lib api` (no duplicate in
  `ALL`, its length is the number of constants); `cargo doc -p cicada --no-deps` has no missing docs.
- [ ] 2. **One route table.** `Scope`, `OPEN_ROUTES`, `WORKER_ROUTES` and `route_scope` public in `cicada-axum`
  (decision 1); `cicada-app`'s `tokens.rs` uses them and drops its own lists, keeping its suffix match and all its
  tests. Verify: `cargo test -p cicada-axum`; `cargo test -p cicada-app --all-features tokens`.
- [ ] 3. **The document.** The `secure` pass after `finish_api` for both routers and `openapi_document()` (decisions 2,
  3 and 4): the scheme with its description, `security` per operation, 401 on every operation that needs a token and
  403 where it needs `operator`, `examples` on `Problem.type`. Rewrite `docs/openapi.json`
  (`CICADA_UPDATE_OPENAPI=true cargo test -p cicada-axum --test openapi`). Verify: the tests of the design's Tests in
  `crates/cicada-axum/tests/openapi.rs`; `cargo test -p cicada-client` (it reads the document).
- [ ] 4. **Changelog and handoff.** An Added line under `## 0.29.1 — unreleased`; `docs-handoff.md` from the design's
  Docs section. No edit to `README.md`, `AGENTS.md` or the handwritten docs. Verify:
  `cargo test -p cicada-examples --test docs`.
- [ ] 5. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada -p cicada-axum
  -p cicada-app --all-targets --all-features -- -D warnings`; `cargo test -p cicada --all-features`;
  `cargo test -p cicada-axum`; `cargo test -p cicada-app --all-features`; the `SampleExecutorTest` E2E class
  (`CICADA_E2E=1 CICADA_E2E_ONLY=SampleExecutorTest cargo test -p cicada-e2e -- --nocapture`), as `serve`'s token check
  changes crate; `openspec validate openapi-token-security --strict`; commit.

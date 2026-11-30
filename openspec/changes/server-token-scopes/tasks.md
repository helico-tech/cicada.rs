# Tasks

Normal lane. Version: 0.29.0, set as builder.md (Version) says. Follow `design.md` and ADR 0087; the spec is
`specs/app/spec.md`. Second of three grouped siblings (ADR 0083): built on `actor-system-trait`, before
`http-actor-system`.

- [x] 1. **The tokens file.** `serve --tokens-file` / `CICADA_TOKENS_FILE` on `ServeArgs` only; the parser of decision
  2 (line numbers, never the text); a usage error with exit code 2 before the store opens; the `--listen` help names
  the file; regenerate `docs/reference/cli.md` (`CICADA_UPDATE_CLI=true`). Verify: unit tests in `tokens.rs` (good file
  with comments and upper-case hex, each refusal, a plain 64-hex token without `sha256:`); `settings.rs` tests (flag
  over variable, missing or bad file names its source, `worker --tokens-file` refused).
- [x] 2. **The check.** The private middleware of decisions 3, 5 and 6 (`sha2`, `subtle`, method + `MatchedPath`,
  suffix match for a nested API, fail closed on no match), the `unauthorized` and `forbidden` constants in
  `cicada::api::problem_types`, the start log of decision 7, and its place before `App::http`'s functions (decision 8).
  Add `sha2` and `subtle` with `cargo deny check advisories` clean. Verify: the table test against
  `cicada_axum::openapi_document()` (every worker route exists, no other template ends with one); the socket tests in
  `crates/cicada-app/tests/app.rs` listed in the design's Tests, the captured log holding no token included.
- [x] 3. **E2E.** `SingleNode` gains a read-only file mount; `SampleExecutorTest` uses a tokens file instead of
  `API_TOKEN`, the executor the worker token, the harness the operator token, and the new step of decision 9. Verify:
  `CICADA_E2E=1 CICADA_E2E_ONLY=SampleExecutorTest cargo test -p cicada-e2e -- --nocapture`.
- [x] 4. **Changelog, handoff, ADR.** An Added line under `## 0.29.0 — unreleased`; `docs-handoff.md` from the design's "Docs
  this breaks"; ADR 0087 stays Proposed. No edit to `README.md`, `AGENTS.md`, `e2e/README.md` or the handwritten docs.
  Verify: `cargo test -p cicada-examples --test docs`.
- [x] 5. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada -p cicada-app
  -p cicada-e2e --all-targets --all-features -- -D warnings`; `cargo test -p cicada --all-features`;
  `cargo test -p cicada-app --all-features`; the `SampleExecutorTest` E2E class; `openspec validate server-token-scopes
  --strict`; commit.

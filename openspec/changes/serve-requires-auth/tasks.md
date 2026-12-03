# Tasks

Normal lane, **BREAKING**. Version: 0.30.0 (start the section; 0.29.4 is dated and being released). Follow
`design.md` and ADR 0090; the spec is `specs/app/spec.md`. Owner decisions A1, F1, host auth kept (2026-12-02).

- [ ] 1. **Auth in code.** `App::tokens(lines)` and `App::host_auth()` (decisions 2 and 3) with rustdoc; the parser of
  `tokens.rs` reads the merged lines of all `App::tokens` calls, errors name `App::tokens` and the line number, never
  the text; `--tokens-file`, `CICADA_TOKENS_FILE` and `Tokens::load` go (decision 4); `HttpContext::token_check`
  rustdoc (decision 7). Verify: `cargo test -p cicada-app --lib` (the parser tests moved to `App::tokens`, merge,
  repeated hash, bad line).
- [ ] 2. **The start rule.** Auth or `--no-auth` / `CICADA_NO_AUTH` before the store opens (decisions 1 and 5), the
  start log (decision 6), the `--listen` help; regenerate `docs/reference/cli.md` (`CICADA_UPDATE_CLI=true`). Verify:
  `settings.rs` tests of the design; `tests/app.rs` (no auth: exit code 2, no database file; `App::tokens` alone: `401`
  without, pass with, `token_check` true; `App::host_auth()` alone with a refusing layer); `tests/token_logs.rs`.
- [ ] 3. **Callers.** Every `cicada-app` test that runs `serve` passes `--no-auth` or gives `App::tokens`;
  `sample-service` as decision 8 (`API_TOKEN` → `App::host_auth()`, `SAMPLE_TOKENS` → `App::tokens`, else
  `--no-auth`), its tests and Dockerfile comments; the E2E nodes and `SampleExecutorTest` (from the mounted tokens file
  to `SAMPLE_TOKENS`, `CICADA_NO_AUTH=true` where no auth). Verify: `cargo test -p cicada-sample-service`;
  `cargo test -p cicada-app --all-features`.
- [ ] 4. **Changelog and handoff.** A `## 0.30.0 — unreleased` section with a summary and **BREAKING** entries (the
  start rule, the tokens file removed, with what to do) and Added entries (`App::tokens`, `App::host_auth`,
  `--no-auth`); `docs-handoff.md` from the design's "Docs this breaks", including `e2e/README.md`. No edit to
  `README.md`, `AGENTS.md`, `e2e/README.md` or the handwritten docs. Verify: `cargo test -p cicada-examples --test docs`.
- [ ] 5. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada-app -p
  cicada-sample-service -p cicada-e2e --all-targets --all-features -- -D warnings`; `cargo test -p cicada-app
  --all-features`; `cargo test -p cicada-sample-service`; `cargo test -p cicada-examples --doc`; the whole E2E suite
  (`serve` changes for every class): `CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture`; `openspec validate
  serve-requires-auth --strict`; commit.

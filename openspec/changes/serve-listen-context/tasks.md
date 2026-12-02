# Tasks

Normal lane. Version: 0.29.3. Follow `design.md`; the spec is `specs/app/spec.md`. Factory's ask (epic 0021).

- [x] 1. **`HttpContext` and `App::http_with`.** The type of decision 2 at the crate root of `cicada-app`, with rustdoc
  on each field (`token_check`: merged routes are never checked by it, ADR 0087); `App::http_with` of decision 1;
  `HttpFn` takes the context and `App::http` wraps its closure; the rustdoc of `App::http` points to `App::http_with`.
  Verify: `cargo build -p cicada-app`, `cargo test -p cicada-app --lib` (the unit test of `routes` in `node.rs` passes
  a context).
- [x] 2. **The bound address.** `serve` reads `local_addr` right after the bind (decision 3), builds the context from
  it and `tokens.is_some()`, and passes it to `routes`. Verify: the socket tests of the design's Tests in
  `crates/cicada-app/tests/app.rs` (port 0 equals the printed address; `token_check` without and with a tokens file;
  `http` then `http_with` in the order of the calls); the existing `App::http` tests still pass.
- [x] 3. **Changelog and handoff.** An Added line under `## 0.29.3 — unreleased` in `CHANGELOG.md`; `docs-handoff.md`
  from the design's "Docs this breaks" (the guide paragraph, the example, the loopback edges). No edit to
  `README.md`, `AGENTS.md` or the handwritten docs. Verify: `cargo test -p cicada-examples --test docs`.
- [x] 4. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada-app
  --all-targets --all-features -- -D warnings`; `cargo test -p cicada-app --all-features`; `cargo test -p
  cicada-examples --doc`; the E2E class this touches through `serve`: `CICADA_E2E=1 CICADA_E2E_ONLY=SampleExecutorTest
  cargo test -p cicada-e2e -- --nocapture`; `openspec validate serve-listen-context --strict`; commit.

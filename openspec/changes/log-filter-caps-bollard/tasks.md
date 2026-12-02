# Tasks

Normal lane, `Release: now`. Version: 0.29.4. Follow `design.md`; the spec is `specs/app/spec.md`. Factory's ask of
2026-12-02 (security: secrets through bollard's debug lines).

- [x] 1. **`log_filter`.** The function of decisions 1-3 and 5 at the crate root of `cicada-app`, with rustdoc (each
  layer that writes needs it; the cap cannot be lifted; an example with `registry().with(fmt::layer().with_filter(..))`).
  Verify: `cargo test -p cicada-app --lib` with the tests of the design's Tests (tracing events, the span directive,
  `bollardx`, a bad directive, and the `log::Record` path through `tracing_log::format_trace`; `log` and `tracing-log`
  as dev-dependencies, `cargo deny check advisories` clean).
- [ ] 2. **`init_logging`.** Decision 4 through a private filter function, `try_init` kept; the rustdoc of `App::run`
  names the cap. Verify: the unit test of that function for `RUST_LOG=debug` and a `RUST_LOG` that does not parse;
  `cargo test -p cicada-app --test app`.
- [ ] 3. **Changelog and handoff.** A Security (or Fixed) line and an Added line under `## 0.29.4 — unreleased` in
  `CHANGELOG.md` (start the section if it is not there; see builder.md, Version); `docs-handoff.md` from the design's
  "Docs this breaks". No edit to `README.md`, `AGENTS.md` or the handwritten docs. Verify: `cargo test -p
  cicada-examples --test docs`.
- [ ] 4. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada-app
  --all-targets --all-features -- -D warnings`; `cargo test -p cicada-app --all-features`; `cargo test -p
  cicada-examples --doc`; the E2E class this touches through `serve`'s logging: `CICADA_E2E=1
  CICADA_E2E_ONLY=SampleExecutorTest cargo test -p cicada-e2e -- --nocapture`; `openspec validate
  log-filter-caps-bollard --strict`; commit.

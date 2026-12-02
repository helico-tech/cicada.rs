# Tasks

Normal lane, `Release: now`. Version: 0.29.3 (the unreleased batch with `serve-listen-context`). Follow `design.md`;
the spec is `specs/app/spec.md`. Factory's bug report of 2026-12-02.

- [x] 1. **The warning.** In `node.rs`, `serve`: a failed write or flush of `Listening on` logs the warning of decision
  1 and goes on serving; the rustdoc of `App::run_with` says a failed write is logged and ignored. Verify: `cargo test
  -p cicada-app --test tasks`, where `a_failed_write_of_listening_on_stops_the_tasks` becomes the test of the design
  (address through `App::http_with`, `GET /ready` 200, the task has not seen `Stopping`, the stop ends with `Ok`).
- [x] 2. **The log line.** The warning found in a captured log, in a test binary of its own as `tests/token_logs.rs`.
  Verify: `cargo test -p cicada-app --test <that binary>`.
- [x] 3. **The binary with a closed stdout.** The process test of the design in `sample-service/tests/sample_service.rs`
  (a `std::io::pipe()` whose reader is dropped before the spawn, stderr to a file, `GET /ready` 200, SIGTERM ends it
  with exit code 0 within a deadline). If it hangs, report it as a design question. Verify: `cargo test -p
  cicada-sample-service --test sample_service`.
- [ ] 4. **Changelog and handoff.** A Fixed line under `## 0.29.3 — unreleased` in `CHANGELOG.md`; `docs-handoff.md`
  from the design's "Docs this breaks". No edit to `README.md`, `AGENTS.md` or the handwritten docs. Verify: `cargo test
  -p cicada-examples --test docs`.
- [ ] 5. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada-app -p
  cicada-sample-service --all-targets --all-features -- -D warnings`; `cargo test -p cicada-app --all-features`;
  `cargo test -p cicada-sample-service`; the E2E class this touches through `serve` and the sample service:
  `CICADA_E2E=1 CICADA_E2E_ONLY=SampleExecutorTest cargo test -p cicada-e2e -- --nocapture`; `openspec validate
  serve-survives-closed-stdout --strict`; commit.

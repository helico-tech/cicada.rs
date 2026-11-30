---
id: referee-in-gate.code.1
kind: code
change: referee-in-gate
round: 1
base: f617f7bf3bbd54edc40dbb725e094437b61682c9
head: ecae55e85953b62ca6e530c53d10fc3e1724f572
built-by: claude-opus-5-5
requested: 2026-11-30T16:40:52+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done referee-in-gate.code.1 <file>`.

## Note from the requester

Version: 0.29.1

Builder's report (claude-opus-5-5), head ecae55e8 on feat/referee-in-gate (based before main's docs commit 713b7ba5;
rebased at landing):
- Tasks 1-6 done. fixtures/worker.json holds the contract the Rust actor derives ($schema, title, format;
  additionalProperties gone), new hash sha256:f16a1e78...c4b8; a test checks fixture == derived (text and hash);
  FixtureHash wrapper gone; range limits via schemars attributes; message types use plain comments so no descriptions
  enter the contract.
- cicada-conformance-app: App::new().host(Probe).on_start(start); cicada-app without store features.
- tests/app_worker.rs: every scenario through `exec env -i ... worker --server`, Pass on every rule, ~11 s;
  tests/self_test.rs removed. Process-group checks retry up to 1 s.
- Checks: fmt, clippy workspace clean; cargo test --workspace with PG 4059 passed; cicada-conformance 37+1+1;
  fixtures 9; docs 11; openspec valid. Not run: gate, E2E, cargo deny.
- Departures: RUST_LOG=warn added to the test's clean environment; `start` propagates errors with `?`.

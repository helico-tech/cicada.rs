---
id: serve-survives-closed-stdout.code.1
kind: code
change: serve-survives-closed-stdout
round: 1
base: 60a505ef2aaeb344e8a9a56b3fdfee0aaef8dbf6
head: 93b77d78c6f260f00716461d00a3c2b23f7a5a9b
built-by: claude-opus-5-5
requested: 2026-12-02T17:50:02+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done serve-survives-closed-stdout.code.1 <file>`.

## Note from the requester

Version: 0.29.3

Builder report (claude-opus-5-5): tasks 1-5 done. node.rs: serve logs tracing::warn! once when it cannot write
Listening on and goes on serving; run_with rustdoc says so. Broken moved to tests/common, new helper
Running::spawn_writing; serve_goes_on_serving_when_the_write_of_listening_on_fails replaces the old test. New test
binary crates/cicada-app/tests/output_logs.rs finds the warning. Process test in sample-service/tests/sample_service.rs
(stdout pipe reader dropped before spawn, stderr to a file); it fails against the old node.rs with exit status 1.
CHANGELOG Fixed entry and updated summary; docs-handoff.md.
Checks: fmt ok; clippy -p cicada-app -p cicada-sample-service --all-features ok; cargo test -p cicada-app
--all-features with PostgreSQL all passed; cargo test -p cicada-sample-service all passed; cicada-examples --test docs
11; E2E SampleExecutorTest passed; openspec validate --strict ok. Not run: workspace, gate.
Open: the spec scenario "The server fails after the tasks started" has no named test left (the old Listening-on test
was its only one); a later proposal may add one.

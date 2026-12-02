---
id: log-filter-caps-bollard.code.1
kind: code
change: log-filter-caps-bollard
round: 1
base: 895b1ac235a9467e4727c3f7fefcb1842ece97ac
head: fa1f262957a9e2e6c9d29c77bc99ad23eca499d3
built-by: claude-opus-5-5
requested: 2026-12-02T18:16:32+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done log-filter-caps-bollard.code.1 <file>`.

## Note from the requester

Version: 0.29.4

Builder report (claude-opus-5-5): tasks 1-4 done. cicada_app::log_filter in the new private module
crates/cicada-app/src/logging.rs, re-exported at the crate root; log and tracing-log as workspace dev-dependencies.
init_logging became logging::init with the private run_filter and keeps try_init; App::run rustdoc names the cap.
CHANGELOG Security and Added entries under the shared 0.29.4 section (rebased onto main 895b1ac2, which holds
flow-step-replaying; one section, one summary for both). docs-handoff.md.
Checks: fmt ok; clippy -p cicada-app --all-targets --all-features ok (before the rebase); cargo test -p cicada-app
--all-features with PostgreSQL 245 passed (after the rebase); cicada-examples --doc 59, --test skill 18 (before),
--test docs 11 (after); cargo deny check advisories ok; E2E SampleExecutorTest passed (before); openspec validate
--strict ok. Removing the cap made 4 of the 5 filter tests fail. Not run: workspace.

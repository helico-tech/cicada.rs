---
id: flow-step-replaying.code.1
kind: code
change: flow-step-replaying
round: 1
base: f6594f1c9bbb5765b5a78754eaaf2ec183499bf6
head: 2ecebaee87483101016d5bf0d19c7f4bb520be14
built-by: claude-opus-5-5
requested: 2026-12-02T18:10:05+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done flow-step-replaying.code.1 <file>`.

## Note from the requester

Version: 0.29.4

Builder report (claude-opus-5-5): tasks 1-4 done. Step::replaying() in crates/cicada-actors/src/flow.rs with rustdoc and
doctest (decision 4); unit test replaying_holds_ahead_of_saved_entries_and_after_a_suspension_in_the_same_execution.
Integration test a_mark_under_not_replaying_is_noted_once_per_point_and_again_by_a_retried_turn in
crates/cicada-actors/tests/flow.rs with a new Op::Mark in the test flow. Version 0.29.4 in Cargo.toml, Cargo.lock, both
SKILL.md, plugin.json, openapi.json; CHANGELOG 0.29.4 unreleased section with Added; docs-handoff.md. Addition: a clause
in the Flow trait rustdoc names the !step.replaying() log line as the one exception to "free of external effects".
Checks: fmt ok; clippy -p cicada-actors --all-targets --all-features ok; cargo test -p cicada-actors --all-features 824
passed; cicada-examples --doc 59, --test docs 11, --test skill 18; openspec validate --strict ok. Not run: PostgreSQL,
workspace.
Note: log-filter-caps-bollard (cicada-app) is built in parallel for the same 0.29.4; shared version files and the
changelog section are merged at landing.

---
id: sandbox-door-budget.code.1
kind: code
change: sandbox-door-budget
round: 1
base: aefae4c4a0960b1c9eaaf9b302126f157c422380
head: dfaa1f828dbc176bfa1df785c2211c9b85f91d88
built-by: claude-opus-5-5
requested: 2026-12-12T20:38:06+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-door-budget.code.1 <file>`.

## Note from the requester

Version: 0.36.3

Builder claude-opus-5-5, head dfaa1f828dbc176bfa1df785c2211c9b85f91d88, rebased on main aefae4c4.

Tasks: all 5. 1-4 in one commit 4859c1fd (new door/usage.rs and door/count.rs; server.rs rewritten); 5 in dfaa1f82 (the
rebase conflicted in the 0.36.3 summary of CHANGELOG.md: main's projection-remove sentence kept, the budget sentence
added).

Checks on the rebased head: fmt; clippy --workspace --all-targets; clippy -p cicada-sandbox --all-targets
--all-features; cargo test -p cicada-sandbox --all-features (door 53, 20 new; unit 66; runner 41; others 16); cargo test
-p cicada-agents 80; scripts/ci/feature-builds.sh and dependency-trees.sh; cicada-examples --test docs 11; openspec
validate --strict. Not run: cargo test --workspace, E2E AgentRunDockerTest.

Departures: `refusals` also counts the 503 after SIGTERM under `stopping` (the design's list does not name it);
`requests` are counted when an exchange ends, so a request cut at the stop counts as sent. Rule names: token, path,
body, query, anthropicVersion, beta, field, model, contextManagement, tool, message, content, maxTokens, budget,
stopping. New optional dependency futures-core (feature door) for the relay stream.

Breaking within the unreleased 0.36.3 only: DoorFile.budget required; DoorFile::new takes a budget; serve takes an
output folder and returns Result<DoorUsage, ServeError>; exit codes gain 1 (last usage.json unwritable) and 2 for an
unwritable --out. Docs: handed off, no blockers.

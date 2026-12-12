---
id: app-projections.code.1
kind: code
change: app-projections
round: 1
base: 298e742b4b59e68a9471b660d96d25da73a72693
head: 44feb1046128b080f9251c35eb9713e77ed135c4
built-by: claude-opus-5-5
requested: 2026-12-12T19:21:04+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done app-projections.code.1 <file>`.

## Note from the requester

Version: 0.36.3

Builder claude-opus-5-5, head 44feb1046128b080f9251c35eb9713e77ed135c4.

Tasks: all 6 done. Code in crates/cicada/src/projection/ (mod.rs, runner.rs, read.rs), system.rs, testing/harness.rs,
App::project in cicada-app (lib.rs, node.rs). projection-store's allow(dead_code) removed; filters_json behind sqlite or
postgres, matches behind testing. cicada-test unchanged (TestActorsBuilder::with(|n| n.project(p)) works).

Checks: cargo fmt --all --check; cargo clippy --workspace --all-targets -D warnings; CICADA_PG_URL cargo test
--workspace 4,864 passed (docs, skill, CLI reference, PostgreSQL reads); cargo check -p cicada with sqlite, postgres,
testing alone and -p cicada-app with sqlite, postgres, tui alone; openspec validate --strict. Not run: E2E (batch class
ClusterApiTest).

Departures from the design: a due scan runs before pending hints, so a steady stream of hints cannot hold off the
periodic scan (the scan does those hints between its pages); the status gives `failing` as a count plus
`failing_actors` (up to 10); the App refusal is a usage error, exit 2, like "two tasks named"; `--types none` help
unchanged (already true), only the worker's error wording changed, cli.md has no diff.

Breaking: none, all additive. Docs: handed off, no blockers (core guide, TestActors, app guide, architecture, AGENTS.md
map, design guide; a fix to projection-store's upgrade text: drop "Nothing declares a projection in 0.36.3 itself").

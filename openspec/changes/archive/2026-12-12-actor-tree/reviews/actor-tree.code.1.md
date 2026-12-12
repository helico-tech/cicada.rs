---
id: actor-tree.code.1
kind: code
change: actor-tree
round: 1
base: b18651ec4aa5f998ac96d0ed53f294f5688ddcc1
head: e783850050de1f26d8049b248428819a62e5cdf4
built-by: claude-opus-5-5
requested: 2026-12-12T13:39:34+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done actor-tree.code.1 <file>`.

## Note from the requester

Version: 0.36.1

Builder: claude-opus-5-5. Head e783850050de1f26d8049b248428819a62e5cdf4 on feat/actor-tree, one commit on main
b18651ec (holds sqlite-open-race). Files: CHANGELOG.md, cicada-app cli.rs, command.rs, lib.rs, operator.rs, new
tree.rs, tests/cli.rs, docs/reference/cli.md, the change's docs-handoff.md and tasks.md.
- Task 1: command and walk in crates/cicada-app/src/tree.rs, wired from cli.rs and operator.rs.
- Task 2: --root.
- Task 3: JSON/YAML; Cli::check takes the parsed host command, so its usage error says `Usage: myapp get actors
  [OPTIONS]`.
- Task 4: cli.md regenerated; Added and Fixed entries in main's 0.36.1 section.
Checks: fmt; workspace clippy -D warnings and -p cicada-app --all-features; cargo test -p cicada-app --all-features (167
lib, 46 tests/cli.rs, rest 0 failed); cargo check -p cicada-app with sqlite, postgres, tui alone and none; --test docs
11; --test skill 18; openspec validate --strict. Not run: PostgreSQL, E2E, gate.
Departures: once --max is used up, each actor not yet read gets one page of 1 to decide whether the walk stopped, so a
tree of exactly --max actors prints no stop line, with no extra requests compared to a full walk. A gone actor in JSON
is {address, labels: {}, gone: true, children: []}. The test actor's Open takes labels and a new Deepen message builds
a 65-parent chain; nodes_types_and_health's expected message count 4 -> 5 and its wide list updated.
Breaking: none. Docs: handed off, no blockers (app guide command-line section, operations On call).

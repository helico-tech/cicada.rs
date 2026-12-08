---
id: command-default-token.code.2
kind: code
change: command-default-token
round: 2
base: 63e11ab7f927f6d3649857dd7d86258bc73e2330
head: 273d26afd93dad4953fc3656ac5d1c060fb43a53
built-by: claude-opus-5-5
previous: ab93440b0ae09b2846a5e27e52f201705506cf09
requested: 2026-12-08T13:41:07+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done command-default-token.code.2 <file>`.

## Note from the requester

Version: 0.32.1

Round 2 after code review round 1 (blocking: the texts on a task's Exit). Builder fixed: the "Other host code"
scenario (task dropped from its WHEN; App::node_config_for), the rustdoc of Exit, the command-exit-code handoff,
decision 8 and the CHANGELOG Added line now say a task's Exit is handled like any other task error (no code change).
Also: two host commands with the same subcommand flag or flag alias are refused (check, decision 10, a scenario, two
tests, rustdoc, changelog, handoff); the_built_in_names_hold_the_aliases_of_the_tree now checks a test tree whose
`get` has aliases g and fetch. Checks: cargo test -p cicada-app --all-features with PostgreSQL 287 passed; clippy
-D warnings; fmt; openspec validate --strict all four; cicada-examples --test docs 11. Workspace test and E2E not
rerun (only command.rs's clash check changed).
Review only the commits after ab93440b.

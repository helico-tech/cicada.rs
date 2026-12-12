---
id: sandbox-runner.code.1
kind: code
change: sandbox-runner
round: 1
base: 2b1409fd892af90e66bf6afe9107e4f6102944f8
head: 4f5944b2da5fb7c4721b61728dfb5beea2cdbeb8
built-by: claude-opus-5-5
requested: 2026-12-12T11:10:41+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-runner.code.1 <file>`.

## Note from the requester

Version: 0.36.0 (BREAKING: AgentEvent gains the public field `cut`; struct literals of all fields must add it)

Builder: claude-opus-5-5. Head 4f5944b2da5fb7c4721b61728dfb5beea2cdbeb8 on feat/sandbox-runner, rebased on main 2b1409fd
(main has moved since by openspec and docs commits only).

Report:
- Version raised to 0.36.0 in Cargo.toml, Cargo.lock, both skills, plugin.json, openapi.json; `## 0.36.0 — unreleased`
  with a BREAKING paragraph (`cut: false` or `..`).
- Tasks 1-4 (binary, run file, checks, checkout, Claude Code config, capped stdout, transcript, session copy, result
  check, end.json, process-1 kill and reaping, SIGTERM): done.
- Task 5: (c) a known kind with fields this version does not know is kept as Unknown, not refused; an unknown delta is
  still not stored. (d) dependency-trees check. (e) made-up request_ids in the recordings. (f) the harness races the
  prompt write against the program's exit, kills the group before reaping on Linux, and drains the output.
- Task 6: done.
Checks: cargo test -p cicada-sandbox --all-features 36 unit, 6 + 20 integration, 8 doc (5 runs plus 1 after rebase and
1 after the version change); workspace clippy -D warnings; crate clippy all features; fmt; Android-target check
(compiles the Linux-only wait); dependency-trees.sh; cargo deny check advisories; --test docs 11; --test skill 18;
cicada-axum --test openapi 16; openspec validate --strict. Not run: gate, E2E, full workspace tests. No leftover
processes.
Departures and findings:
- On macOS one group kill can miss a child forked at that moment (1 run in 8 waited 1 s), so the harness repeats the
  kill every 50 ms while output is open; 80/80 runs fast after.
- Claude Code 2.1.346 checked without an API call: the `@<work>/CLAUDE.md` import is followed; with
  --setting-sources user the checkout's CLAUDE.md, .claude/skills and .claude/agents are not read otherwise. Session
  file at <config>/projects/<cwd>/<id>.jsonl. No fallback needed.
- Not as process 1, a SIGTERM drops the run, which kills the group at once (design decision 6); the spec says SIGTERM
  first, then SIGKILL after 3 s — check whether the spec and the code agree.
Docs: handed off, no blockers.

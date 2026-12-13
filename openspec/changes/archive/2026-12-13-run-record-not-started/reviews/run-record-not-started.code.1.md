---
id: run-record-not-started.code.1
kind: code
change: run-record-not-started
round: 1
base: 8c00ce6e9ecd63305acb8ed14c112be0dee0a92c
head: 1f7514f54ba9ba7defff0d93f6a2ca588f7ae424
built-by: claude-opus-5-5
requested: 2026-12-13T05:23:23+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done run-record-not-started.code.1 <file>`.

## Note from the requester

Version: 0.38.0. BREAKING (AGENTS_VERSION 4).

Built by a Claude builder on main bdcfbfff; the change loop rebased it cleanly onto main 8c00ce6e (only
`openspec/changes/` moved), its own diff unchanged. The design went through four rounds.

Builder's report, in short:
- Task 1: a saved step `forget`, last on the three paths that end before the container (missing secret; permit not
  granted; place not granted, after the permit's release); a failed remove logged at `warn` with the run's address and
  the key, and named in `outputs`.
- Task 2: the `container` end names `outputs`, set inside `decide` (saved with `read`); the `outputsUnavailable` end too.
- Task 3: the cleanup runs `forget` last when the main journal has `setup` and no `start`; a failed remove only logged.
- Task 4: `AGENTS_VERSION` 4 with its rustdoc; the 3 contract snapshots recorded again; a 0.37.0-shaped main journal
  waiting for its permit, and cleanup journals parked at `permit:wait` and `doorEnd`, replay through to `forget`.
- Task 5: version 0.38.0 everywhere; `## 0.38.0 — unreleased` with a summary, a BREAKING upgrade note, Changed and
  Fixed entries; handoff.
- Checks: cargo test -p cicada-agents --all-features 239 passed; cicada-examples 284 passed; E2E AgentRunDockerTest 12
  passed; fmt, clippy workspace -D warnings and cicada-agents all features, rustdoc -D warnings, feature-builds.sh,
  openspec validate --strict. Not run: gate, PostgreSQL.
- Test choice: "failed for good before its container" saves a setup with an empty placement need, which makes the main
  code fail for good (a journal that does not match the code leaves the run Running instead).
- Docs: handed off, not blocked.

Do not run Docker or the E2E suite.

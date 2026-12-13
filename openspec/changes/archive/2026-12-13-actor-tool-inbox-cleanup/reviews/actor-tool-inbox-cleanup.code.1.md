---
id: actor-tool-inbox-cleanup.code.1
kind: code
change: actor-tool-inbox-cleanup
round: 1
base: 72eacf28ac732fa464f455401af604081a2f1437
head: 9619c073c628193cbb49eabe6a51cb428913c69b
built-by: claude-opus-5-5
requested: 2026-12-13T04:29:30+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done actor-tool-inbox-cleanup.code.1 <file>`.

## Note from the requester

Version: 0.37.1.

Built by a Claude builder on main 4965544a (v0.37.0); the change loop rebased it cleanly onto main 72eacf28 (only
`openspec/changes/` moved), its own diff unchanged.

Builder's report, in short:
- Task 1: a private `set_up` in `crates/cicada-agents/src/actor_tools.rs` creates the inbox, sends `expire` and deletes the
  inbox if that send is refused; `call` runs it with `tokio::spawn` and awaits it; a panicked or cancelled task answers
  `the tool <tool> could not create its inbox; see the node's log`, cause logged; the rustdoc names the crash gap.
- Task 2: `wait` keeps whether its last read failed; at the limit it answers `the tool <tool> could not read its
  call's inbox; see the node's log`; a silent target keeps `no answer came within N seconds`; "A call." names both.
- Task 3: version 0.37.1 in Cargo.toml, Cargo.lock, both SKILL.md, plugin.json, docs/openapi.json (regenerated);
  CHANGELOG opens `## 0.37.1 — unreleased` with two `Fixed` entries; handoff written.
- Departure, on the change loop's word: 0.37.0 is released with `ActorTools`, so a 0.37.1 `Fixed` section instead of
  amending 0.37.0's `Added` entry (overrides the design's Breakage line and task 3; the handoff says so). The
  dropped-call test also checks the desk got nothing; the silent target is checked inside the undecodable-state test.
- Checks: fmt; clippy -p cicada-agents all targets all features -D warnings; cargo test -p cicada-agents --all-features
  231 passed (actor_tools 13); rustdoc -D warnings; feature-builds.sh; openspec validate --strict; openapi test 16;
  skill tests 18. Not run: E2E, PostgreSQL, workspace-wide tests.
- Docs: handed off, not blocked.

Do not run Docker or the E2E suite.

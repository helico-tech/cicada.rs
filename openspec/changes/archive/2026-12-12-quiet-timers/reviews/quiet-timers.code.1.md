---
id: quiet-timers.code.1
kind: code
change: quiet-timers
round: 1
base: b18651ec4aa5f998ac96d0ed53f294f5688ddcc1
head: c35eafad6e785ec36e3abcd2aa3c7f96d2362da6
built-by: claude-opus-5-5
requested: 2026-12-12T13:40:48+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done quiet-timers.code.1 <file>`.

## Note from the requester

Version: 0.36.1

Builder: claude-opus-5-5. Head c35eafad6e785ec36e3abcd2aa3c7f96d2362da6 on feat/quiet-timers, three commits on main
b18651ec.
- Task 1 (cicada-actors): the pool's Check, the member's Offer (system.send_with), the scheduler's Tick and the
  node-down monitor's Poll carry Retention::REMOVE_ON_DONE; one new test per scenario.
- Task 2 (cicada-containers): the container actor's Poll the same; one scenario test.
- Task 3: Changed entry under 0.36.1, one sentence added to that section's summary; docs-handoff.md.
Checks: cargo test -p cicada-actors --all-features 983; -p cicada-containers --all-features 453; dependants
(cicada-agents, cicada-otel, cicada-examples, cicada-sample-service) 394; --test docs 11; --test skill 18; clippy of
both crates --all-features -D warnings, workspace clippy, fmt; openspec validate --strict. Not run: gate, PostgreSQL,
E2E.
Changed existing tests: seven asserted a timer's outcome listed done. Five now assert the message is gone from lookups
through a new helper `hidden` (tests/common); a redriven or retried copy keeps the hidden retention. The node-down
replay test checks the same id with attempt 1 while it waits instead of the finished record. placement_duplicate.rs
counted offers from the outcome list; it now counts them with a TurnObserver and asserts no done Offer is listed.
Breaking: none to API, wire or contracts; listings change, and get message / get caused answer not found for a hidden
timer. Docs: handed off, no blockers (operations On call, actors guide, containers guide).

---
id: sandbox-door-egress.code.2
kind: code
change: sandbox-door-egress
round: 2
base: 442ef6a92e10aeea1a8aaf44a067fa973a1ef932
head: 21dbd09fabc5d0829f35780b14069ddb5507bf4e
built-by: claude-opus-5-5
previous: 1354ee2d08545543951862086c2dfd195d666c7c
requested: 2026-12-12T23:43:58+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-door-egress.code.2 <file>`.

## Note from the requester

Version: 0.37.0

Round 2: head 21dbd09fabc5d0829f35780b14069ddb5507bf4e (the builder's e03d079a rebased by the loop onto main 442ef6a9, which moved only in
openspec/changes/). Previous head 1354ee2d.

Blocking (handoff item 3): the handoff quotes the actual 403 message ("the door refuses: registry.example.com:443 is
not a host the run may reach"), says the rule is counted only in usage.json's refusals and the name in
egress.refusedHosts; the changelog says the same.

Notes: 1. src/main.rs help text rewrapped at 120. 2. a_bad_config_exits_2_before_it_listens in tests/door.rs has a
case with private on a *. entry (exit 2, message "is a wildcard with private"). 3. the system resolver looks up
`name.` (absolute); curl through the rebuilt binary still gets 200 from https://example.com/. 4. each connect attempt
its own 10 s, at most the first 3 allowed addresses; new test
each_attempt_has_its_own_10_seconds_and_at_most_3_addresses_are_tried (four addresses, three silent: 504 after at
least 30 s of virtual time, exactly the 3 silent ones tried); recorded in design decision 3, the changelog, the module
doc and the handoff. 5. absolute-form caveat in handoff item 3 (a client reaches GET /ready and POST /v1/messages
directly; sandbox-egress-run sets NO_PROXY to the door's host); the changelog says every absolute-form request is
refused.

Checks (the builder's, before the loop's rebase): fmt; clippy -p cicada-sandbox --all-targets --all-features -D
warnings; cargo test -p cicada-sandbox --all-features 215 passed (tests/egress.rs 12 tests, 15 repeated runs); cargo
check --no-default-features; openspec validate --strict.

Please keep this round short: check the fix commits since 1354ee2d (minus the rebase) against round 1's findings.

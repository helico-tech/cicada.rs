---
id: permits-reply-route.code.1
kind: code
change: permits-reply-route
round: 1
base: 8e87102eda9ef373c7a90062e5925f63b3d80b39
head: 25a0814e07342631e46ead1dba8ed6fa53cdb44f
built-by: claude-opus-5-5
requested: 2026-12-07T13:45:45+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done permits-reply-route.code.1 <file>`.

## Note from the requester

Version: 0.31.0

Grouped change (ADR 0083): this branch builds `permits-reply-route` and `placement-reply-route`; the design, tasks and handoff are in `openspec/changes/permits-reply-route/`, the sibling's proposal and spec delta in `openspec/changes/placement-reply-route/`. Review both against the one branch.

Builder's report (claude-opus-5-5): all six tasks done. Checks: fmt clean; clippy workspace and cicada-actors all-features -D warnings clean; cicada-actors all-features 880 passed; cicada-examples --doc 63, --test docs 11, --test skill 18; cargo test --workspace with CICADA_PG_URL 4161 passed; both changes validate strict. Not run: gate, E2E.
Departures: the "Gone before told" test writes the pool's state directly to get a route holder not yet told (the builder says a real Notify always runs before a Gone; please check whether that order is reachable through messages, e.g. with a backlog where Check and Gone are due before the Notify). One existing placement test changed mechanically (`a_tell_gone_from_another_sender_is_refused`: message_type Some, reply_request None).
Added on request: rustdoc of acquire_with and ask_with says one request ID per run instance and attempt, drawn once in a step.
New contract hashes: cicada.permits sha256:fe4129f0…, cicada.placement sha256:98521051….
Docs: handed off (actors guide permit and placement sections, "What frees a permit", architecture cicada-actors row, upgrade section 0.31.0); no blockers.

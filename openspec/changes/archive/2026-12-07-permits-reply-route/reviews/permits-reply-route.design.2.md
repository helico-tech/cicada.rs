---
id: permits-reply-route.design.2
kind: design
change: permits-reply-route
round: 2
requested: 2026-12-07T13:07:26+01:00
---

Follow `.claude/skills/review-loop/design.md`, and hand in the report with `python3 scripts/review.py done permits-reply-route.design.2 <file>`.

## Note from the requester

Round 2. Round 1 (`.reviews/permits-reply-route.design.1.result.md`) said not yet. Changes since:
- Blocking 1: checked helpers that return the `step.request` builder (decision 1); the wait takes no deadline, with Cancel-then-wait as the way to stop (decision 2); placement `gone` to a route holder not yet told (decision 4, `TellGone` gains the route); operator Release before Notify documented.
- Blocking 2: the reversal of ADR 0058 for routes and its risk (a container outliving its deleted run) stated in decision 6, ADR 0091 and the spec.
- Blocking 3: MODIFIED blocks for "Every Acquire is answered…", "An undelivered grant comes back" (the `cancelled` exception) and "Audit asks every request…".
- Notes: docs handoff lines added (architecture row, guide "What frees a permit", the maintenance window); `cancelled` uses the request's stored headers and correlation id; spec scenarios for decoding and unwatching; no `#[non_exhaustive]` (the crate uses it nowhere).
- Q1 and Q2 answered from Factory's design (`agent-run.md` lines 263, 267, 296): its permit and place waits have no deadline, and it plans for runs deleted without cleanup, wanting them freed.
Check that the fixes hold; a short report is enough.

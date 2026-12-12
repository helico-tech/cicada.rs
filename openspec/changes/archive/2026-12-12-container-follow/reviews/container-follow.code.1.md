---
id: container-follow.code.1
kind: code
change: container-follow
round: 1
base: 336880cdb45f0e21007357e33d628ee467bf5230
head: 8cfa9d0f406bf6355aa171feb76241cce825e470
built-by: claude-opus-5-5
requested: 2026-12-12T10:02:47+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done container-follow.code.1 <file>`.

## Note from the requester

Version: 0.35.0

Builder (claude-opus-5-5) report, head 8cfa9d0f406bf6355aa171feb76241cce825e470 on feat/container-follow (base 336880cd):

- Tasks 1-5 done: ContainerRuntime::follow_logs with an Unsupported default, FollowedLine, LogFollow; futures-core a
  plain dependency; cursor counting shared with Pager through a private Counter. Fake: follow, Method::FollowLogs,
  Call::FollowLogs, fail_follows. Docker follow; 3 new E2E steps and a follow check in the driver `none` step.
  Version 0.35.0 everywhere, openapi regenerated, changelog under 0.35.0 unreleased, docs-handoff.md.
- Checks: fmt; clippy workspace -D warnings and cicada-containers all features; cargo check -p cicada-containers alone
  and with each of 5 features; cargo test -p cicada-containers --all-features 452 passed; E2E ContainerDockerTest 45
  passed; examples doc 81, docs 11, skill 18; cargo test --workspace with PG 4534 passed; openspec validate strict.
- Departures (please judge): (1) for a created container Docker ends the read at once; the backend does not check the
  status itself, so driver `none` still gives Unsupported before start (E2E proves both); (2) a 404 or 409 when the read
  starts (removed between lookup and read) ends the stream, as a removal during the read; (3) the fake's fail_follows
  drops lines not yet given, so the error comes next.
- Note for the loop: the version 0.35.0 and its changelog section are also opened by flow-keep (BREAKING), built at the
  same time; merged at landing.
- Docs: handed off, no blockers.

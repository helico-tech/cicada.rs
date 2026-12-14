---
id: bound-post-handler-io.code.1
kind: code
change: bound-post-handler-io
round: 1
base: b2802d18d6154dd31b3202fe73bcd7e99c9b8911
head: bedd92e66ed9f809cd72cf0e0d5129a60680a9b4
built-by: gpt-6.3-astra
requested: 2026-12-14T16:27:06+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done bound-post-handler-io.code.1 <file>`.

## Note from the requester

Version: 0.40.2

All six tasks complete on feat/bound-post-handler-io, rebased onto b2802d18.
1. PostgreSQL discards connections interrupted in open transactions.
2. SQLite settles interrupted writes from BEGIN onward, including when a caller drops the future outside its live runtime.
3. Typed and raw creates share one post-handler read budget on nodes and workers.
4. Local commits, retries and fallback share a separate budget. Unanswered commits wake dispatch without release or observer completion.
5. The existing stale-commit regression now proves the submitted write remains fenced after timeout and another claim.
6. Added the changelog and docs handoff. Version pins already held 0.40.2.

Checks passed with 2,240 core tests including PostgreSQL and doctests, 11 documentation tests, and zero failures. Formatting, all-target/all-feature Clippy with warnings denied, strict OpenSpec validation and git diff --check passed. The batch gate owns workspace and E2E checks.

Example from the new deadline regression
```sh
cargo test -p cicada --all-features --lib the_final_create_check_and_the_commit_can_each_answer_at_their_own_deadline
```
Both calls succeed at their respective 30-second deadlines.

No design departures, open questions, new public concepts or breaking changes. Docs handed off, no blockers.

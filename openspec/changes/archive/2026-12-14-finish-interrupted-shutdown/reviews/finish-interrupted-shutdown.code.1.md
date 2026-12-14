---
id: finish-interrupted-shutdown.code.1
kind: code
change: finish-interrupted-shutdown
round: 1
base: 069e8d45917174218b504d05fba5db5e35a7bd89
head: 588be341864769145f6f7e0d33d57bafb1a58f48
built-by: gpt-6.3-astra
requested: 2026-12-14T16:14:08+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done finish-interrupted-shutdown.code.1 <file>`.

## Note from the requester

Version: 0.40.2

All three tasks complete. Node cleanup continues without waiters, stops projection runners and the heartbeat, and removes the node row. Both new regressions failed before the fix. Worker cleanup covers polling and manual batches, retains the first automatic error and keeps the source open. Updated version 0.40.2, OpenAPI, changelog and docs handoff.

All checks passed with zero failures. Focused checks covered 45 node tests, 50 worker and shutdown unit tests and 18 worker integration tests. The full cicada suite passed 2,230 tests with PostgreSQL and all features. OpenAPI generation and drift checks passed 16 tests each. All 18 skill tests passed. Cargo check, formatting, Clippy and strict OpenSpec validation passed. The final rebase added only unrelated OpenSpec files. Formatting and strict validation passed again afterward. The batch gate owns workspace and E2E checks under ADR 0083.

From the paused-time worker test, with a manual turn in progress,

```rust
assert!(timeout(secs(1), worker.stop_with_grace(secs(3))).await.is_err());
assert_eq!(worker.state(), NodeState::Stopping);
eventually(secs(5), || async { worker.state() == NodeState::Stopped }).await;
```

No design departures, open questions, new concepts or breaking changes. Docs handed off, no blockers.

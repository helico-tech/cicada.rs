---
id: trim-turn-task-inputs.code.1
kind: code
change: trim-turn-task-inputs
round: 1
base: 9fc5280fede3d3749ce43fef2186558a4cedda40
head: ff9df7a7d10cf3d5a1cfbee09a3d9234b34350ea
built-by: gpt-6.3-astra
requested: 2026-12-14T16:32:25+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done trim-turn-task-inputs.code.1 <file>`.

## Note from the requester

Version: 0.40.2

Both tasks completed on feat/trim-turn-task-inputs. The lease keeper now receives the actor address, message ID and epoch. The overtime warning receives just the address and message ID. Inspection confirmed that ordinary turns now clone the full Claim once, down from three times. This saves two copies each of actor state and message payload. No allocation benchmark was run.
Updated the changelog and docs handoff, retaining version 0.40.2.

All 82 focused tests passed. The full cicada suite with all features and PostgreSQL passed 2,240 tests with zero failures or ignored tests. Formatting, Clippy with warnings denied, strict OpenSpec validation and git diff --cached --check passed. Workspace checks and the gate remain with the batch under ADR 0083.

The existing lease.rs test confirms that a 95-second turn still renews nine times.

```rust
assert_eq!(system.run_due_turns(1).await.unwrap(), 1);
assert_eq!(store.faults.0.load(Ordering::SeqCst), 9);
```

No design deviations, open questions, new user concepts or breaking changes. Docs handed off, no blockers.

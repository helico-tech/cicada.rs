# Finish shutdown when its caller stops waiting

## Decisions

1. A started node and a worker in New or Started give exactly one drain to an owned Tokio task.
   Under the existing lifecycle lock, the first stop sets Stopping, uses the existing dispatch and lease admission checks and transfers
   responsibility to that task without an intervening await. It fixes the grace period. A future dropped
   before that transition need not start a stop. A node in New still closes its hints and stops immediately.
   A worker in New may have manual turns, so it must drain. Do not spawn a task per waiter.

2. A caller in Stopping waits for the same completion, including a caller with a different grace period.
   Publish Stopped only after normal cleanup, then signal all waiters with a retained result, also for
   late subscribers. Use the worker's existing stopped signal. On the node use a private retained signal
   or equivalent. Keep start serialized with the transition. A stop that races a late worker registration
   still prevents it from starting. No public type or option changes.

3. Keep the existing shutdown sequence and timeouts. Close projection hints at stop, finish dispatch, drain
   or cancel tracked turns, stop sweeps and projection runners, stop the node heartbeat and attempt to
   remove its row last. Preserve logging on store error. The worker stops polling, drains and cancels
   tracked work under the existing rules, including manual batches. Keep the first recorded automatic
   error and avoid joining the task that initiated automatic stop (ADR 0039). Never close the store or
   the source. Never release a returned handler's claim to rerun it (architecture G6).
   These rules apply while the runtime runs. They add no hard bound for a hung driver or blocking work.

4. Resuming the drain from a second caller would leave background work alive when no caller returns.
   A per-caller timeout would change the first caller's grace and repeat cleanup. Leave Store::close
   and its separate cancellation semantics alone. Store change streams keep their own lifetime.
   The node's manual run_due_turns still has its own cancellation and stays outside its tracker.

## Verification and docs

Use paused time with a live turn. Cancel the first waiter after Stopping, try different grace periods,
and prove that cleanup proceeds with no waiters. Check the node row after another heartbeat interval
and the end of projection work by changing a source after stop and counting rows calls.
Observe Stopped before another stop in no-waiter tests under a bounded virtual timeout. Retain the worker's automatic-stop and handler-end tests.
No existing doc block, link, guarantee row or skill route breaks. Hand off the waiting semantics and
runtime lifetime to the core and worker guides. No guarantee or wire format changes.

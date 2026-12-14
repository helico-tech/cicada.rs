# Proposal

## Why

A host can time out while waiting for stop. Dropping the first stop future during the grace period leaves
`ActorSystem` in `Stopping`. A later call returns without completing cleanup. On `Worker` the later call waits
for a signal only the dropped future could send. Both cases reproduced on virtual time at be3bedbc.

## What Changes

Give shutdown one owner that survives a waiter going away. Let every waiter see the same completion.
Preserve the grace period, the worker's first error and the rule that a returned handler's lease is never
released for a rerun. Test a dropped first waiter during a long turn, a second waiter, final state and cleanup
on both executors. Cover the node heartbeat and projection runners as well.

Out of scope are new shutdown options, forced cancellation of blocking code and closing a host's store.

## Order

After `agent-images-trixie`, before `transcript-retry-progress`.

## Impact

Crates: cicada

# Proposal

## Why

Starting a turn clones the claim for work, renewal and the overtime warning. A claim owns both the
actor's JSON state and the message payload. Neither background task reads those values.

## What Changes

Pass only identity and fencing information to the keeper and overtime warning. Keep the handler,
observer and commit inputs unchanged. Check the allocation savings or count copies with large inputs.

Out of scope are public type changes, scheduler changes, new dependencies and changes to retry or
cancellation policy.

## Lane

Lane: fast

## Order

After `node-client-dot-segments`, before `catalog-door-section`.

## Impact

Crates: cicada

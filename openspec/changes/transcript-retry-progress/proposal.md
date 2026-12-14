# Proposal

## Why

An ended run with no transcript file falls back to the stored log. Each successful check for the absent
file clears the error count before the next log read. Six unavailable log reads followed by success give
a clean end. A lasting log outage can keep the reader alive indefinitely.

## What Changes

Count failures until the reader makes progress on the operation it needs. Keep checking for a run's end
during recovery. Check the same rule for opening a follow after reading the log cursor. Test five failures
then recovery, a sixth failure, the elapsed delays, the final SSE event and release of any follow permit.

Out of scope are changes to the event format, log storage and the number of retries.

## Order

After `finish-interrupted-shutdown`, before `bound-post-handler-io`.

## Impact

Crates: cicada-agents

# Proposal

## Why

The executor checks its retry budget after an error. An outstanding registry read or local commit can
consume the whole budget while the keeper still renews. A delayed registry read held a 30 second lease
through 95 seconds in a virtual time test. The handler had already returned.

## What Changes

Apply the time limit to in-flight work and check it before another attempt. Distinguish a read that
timed out from a commit that may have applied. For the latter, preserve fencing, stop renewing, wake for
possible effects and never release for a rerun or substitute a failure commit. Share a read budget across buffered creates. Before timing out
SQL operations, discard PostgreSQL connections left in a transaction and settle interrupted
SQLite writes even when their handle goes idle.

Test pending calls with healthy renewals, a lost acknowledgement and recovery by another node.
Out of scope are new timeout settings, handler retry policy changes and changes to the worker protocol.

## Order

After `transcript-retry-progress`, before `node-client-dot-segments`.

## Impact

Crates: cicada

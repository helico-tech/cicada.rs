# Proposal

## Why

The 0.40.2 gate at 5e399f4f failed in `the_ninth_call_waits_for_a_place` with zero calls seen
instead of eight. Acquiring every place and queuing one more call can happen before the first
HTTP requests reach the fake server. All 140 isolated reruns on each of the previous and current
binaries passed. The sandbox sources were identical in both.

## What Changes

Wait for the fake server to observe the admitted requests before counting them, while they are
still held. Keep an independent check of one waiting request, the exact number admitted and the
nine successful answers and usage. Synchronize on the actual observations with a bounded wait.

Out of scope are production changes, a change to the limit, extra fixed sleeps or retries of failed tests.

## Lane

Lane: fast
Release: now

## Order

After `trim-turn-task-inputs`, before `catalog-door-section`.

## Impact

Crates: cicada-sandbox

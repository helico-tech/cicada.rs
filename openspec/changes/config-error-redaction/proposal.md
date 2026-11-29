# Proposal

## Why

`remove-tray` returned `cicada-app`'s config code to its 0.25.0 form. Its errors for a config file that does not parse
can quote parts of the file, a token among them, and such an error can reach a worker's log. 0.25.0 behaved the same,
so nothing got worse, but a credential in a log is a leak (code review 2 of `remove-tray`, 2026-11-29).

## What Changes

- An error about a config file names the file, the line and what is wrong, but never quotes the file's values.

## Out of scope

- Any other change to the config file, its commands or its locking.

## Order

After `worker-view`. Before `reply-best-effort`.

## Impact

Crates: cicada-app.

`crates/cicada-app/src/config.rs` and its tests.

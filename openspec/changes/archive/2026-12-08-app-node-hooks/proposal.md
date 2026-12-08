# Proposal

## Why

A host that runs nodes with `App` sets up a few things itself today (Factory's `main.rs`): extra help text after
Cicada's for `serve` and `worker`, tokens that only `serve` should load (reading a secret store for `worker` is wasted
and can fail), and its own default log filter. The owner approved the ask on 2026-12-08 (J2).

## What Changes

- `App::node_help(text)`: text printed after the help of `serve` and `worker`.
- `App::tokens_with(f)`: `serve` calls `f` for its token lines; other commands never call it.
- `App::log_default(directives)`: the default log filter. `RUST_LOG` wins; a directive that does not parse fails the
  start.

## To decide

- How `tokens_with` and `tokens` combine (one replaces the other, or an error for both).
- Whether `node_help` is one text or one per command.
- Where the filter is parsed: when `App` is built, or at the start of the command.

## Out of scope

- A token file made by `serve` (`App::local_token`, declined in J2).
- Log formats.

## Order

After `app-host-command`. Before `flow-pool-steps`.

## Impact

Crates: cicada-app.

Additive public API of `cicada-app`; touches `serve` and `worker` (E2E class of the node start). The app guide through
the handoff.

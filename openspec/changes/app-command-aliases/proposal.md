# Proposal

## Why

The code review of `app-host-command` (2026-12-08) found that the clash check of `App::command` looks at names, ids,
long and short flags, but not at aliases (`alias = "server"`, `short_alias = 'V'`) of the host's command or its
arguments. Its reason, that a name means the same in every build, covers aliases too. Two rustdoc lines are also
short: `node_command` does not say that host commands answer false, and `App::command` leaves "or a global flag" out
of the warning that a new built-in name breaks hosts.

## What Changes

- The clash check also refuses a host command alias that equals a built-in name, and argument aliases that equal the
  reserved flags.
- The two rustdoc lines.
- From the code review of `app-tests-wait-for-node`: `crates/cicada-app/tests/cli.rs` (`nodes_types_and_health`, about
  line 437) reads the node list right after `system.start()`; low risk on its single-threaded runtime, but it can
  wait for the row the same way.

## Out of scope

- The type's own subcommands (not checked, by design).

## Order

After `app-tests-wait-for-node`. Before `actor-last-turn`.

## Impact

Crates: cicada-app.

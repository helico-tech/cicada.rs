# Proposal

## Why

An app built with `App` gets `serve`, `worker` and the operator commands. A host that wants a command of its own (Factory:
`run`, which starts a run and follows it) must catch it before `App` parses the command line, and then find the server
and the token itself, the way the operator commands already do (contexts, `--token`, `CICADA_TOKEN`). The owner
approved the ask on 2026-12-08 (J2).

## What Changes

- `App::command::<C: clap::Args>(name, about, run)`: a host command next to the built-in ones. `run` gets the parsed
  arguments and an operator context.
- The operator context resolves the server, token and headers as the operator commands do, with a default server the
  host gives, and builds a `cicada-client` client with a timeout.

## To decide

- The context's type and what it exposes (the resolved target, a client builder).
- Sync or async `run`, and its error type and exit code.
- How a host command shows in `--help`, and whether `node_command` sees it as a node command (it does not).

## Out of scope

- A token file that `serve` makes for local runs (`App::local_token`, declined in J2: `--no-auth` covers local runs,
  ADR 0090).
- Changing the built-in operator commands.

## Order

After `flow-journal-time`. Before `app-node-hooks`.

## Impact

Crates: cicada-app.

Additive public API of `cicada-app`; the app guide through the handoff.

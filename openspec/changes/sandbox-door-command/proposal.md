# Proposal

## Why

Only a Claude Code run has a door, so a `command` run cannot use an egress profile (`sandbox-egress-run` refuses it
with `egress.harness`). ADR 0097 suggests a setup run, a `command` run with network before the agent's run, such as
`npm ci`. Split from `sandbox-egress-run` on 2026-12-12, for when a host asks.

## What Changes

- The door's LLM part becomes optional in `DoorFile`: a door with egress only serves the proxy.
- A `command` run with a profile gets a door with its hosts, and no key or budget.
- `egress.harness` and `tool.harness` (`sandbox-mcp-catalog`) go away: a `command` run with tools gets them
  through its door too.
- A door's outputs (`{prefix}door-<id>`) are never named by `RunEnd::outputs`, so a host that deletes by `outputs`
  without `output_retention` keeps them for good (from `run-record-not-started`'s design review 2, note 5): name them
  in the end, or remove them with the door.

## Order

After `run-record-not-started`. Before `sandbox-real-run`.

## Impact

Crates: cicada-agents, cicada-sandbox, cicada-e2e.

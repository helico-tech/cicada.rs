# Proposal

## Why

Only a Claude Code run has a door, so a `command` run cannot use an egress profile (`sandbox-egress-run` refuses it
with `egress.harness`). ADR 0097 suggests a setup run, a `command` run with network before the agent's run, such as
`npm ci`. Split from `sandbox-egress-run` on 2026-12-12, for when a host asks. Factory asked on 2026-12-13 (its gap 1,
the most blocking): its `command` runs need named hosts, OSV-Scanner's `api.osv.dev` and the package registry
(`registry.npmjs.org`, later others).

## What Changes

- The door's LLM part becomes optional in `DoorFile`: a door with egress only serves the proxy.
- A `command` run with a profile gets a door with its hosts, and no key or budget.
- `egress.harness` goes away; `tool.harness` stays, as no host asked for tools in a `command` run (design, decision
  3).

## Order

After `sandbox-real-run`. Factory asked for it on 2026-12-13, so it no longer waits.

## Impact

Crates: cicada-agents, cicada-sandbox, cicada-e2e. **BREAKING** through the agent contract snapshots (`AGENTS_VERSION`
5).

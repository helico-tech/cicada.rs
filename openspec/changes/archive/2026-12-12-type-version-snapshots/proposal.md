# Proposal

## Why

`type-versions` lets a node with a higher version of a type take over from older nodes. It helps only when authors
raise the number. A contract that changes while its version stays is refused at the start of the new node, during a
deploy. Cicada's own types change too: eight releases changed the contract of a flow or a ready-made actor. Split off
`type-versions` on 2026-12-12 to keep both small.

## What Changes

- `cicada_test::assert_contracts_match` records each type's version in its snapshot and fails, before a deploy, when a
  contract changed and its version did not: `billing.invoice: contract changed; raise VERSION to 2, or give the type a
  new name`. A lower version fails too.
- Flows and container jobs get a `VERSION` for the host and a base version for Cicada's part (`FLOW_VERSION`,
  `CONTAINER_VERSION`, 0 now), so a later change of Cicada's part raises Cicada's number and no host's. The ready-made
  actors keep version 1 until their next change.
- `docs/reference/contracts` records the versions, and its test asks for a raised version on a change.

## Decided

In the change loop on 2026-12-12, under the owner's standing yes; `design.md` holds the decisions.

## Out of scope

- Raising any version now: no contract changes in this change.

## Order

After `type-versions`. Before `flow-keep`.

## Impact

Crates: cicada, cicada-axum, cicada-test, cicada-actors, cicada-containers.

The contract snapshots and their reference files. The actors and app guides through the handoff.

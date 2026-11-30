# Proposal

## Why

A flow cannot take a container actor's end message, so Factory writes a small actor per container job for each flow
(scanner, suites, sessions) only to receive `ContainerEnd` and pass it on. 0.27.0 gave flows `ReplyRoute` and
`request_flow`; the container actor could answer the same way. Factory suggested this on 2026-11-29 as low priority.

## What Changes

- **BREAKING:** the container actor takes `StartWithReply` with a reply route (`ReplyTo<ContainerEnd>`), and sends
  the end through it, so a flow can own a container directly with `Step::request`. The contract of every container
  job type changes, so this ships in the next minor, 0.29.0, after 0.28.1 (design).

Decided in the design: the route next to today's `Start` and its target; one caller per container once a route is
involved (as for a flow run); the contract change of every container job type; no `Step` helper.

## Out of scope

- Other actors' reply routes.

## Order

After `storable-values`. Before `actor-system-trait`.

## Impact

Crates: cicada-containers.

The container actor (`crates/cicada-containers/src/actor`) and its test contract; `cicada-containers` now depends on
`cicada-actors`, which does not change (no `Step` helper, design). A new ADR. **BREAKING** for every container job
type's contract. Docs handoff: the containers guide's actor part and the flows part of the actors guide.

# Proposal

## Why

A flow cannot take a container actor's end message, so Factory writes a small actor per container job for each flow
(scanner, suites, sessions) only to receive `ContainerEnd` and pass it on. 0.27.0 gave flows `ReplyRoute` and
`request_flow`; the container actor could answer the same way. Factory suggested this on 2026-11-29 as low priority.

## What Changes

- The container actor's `Start` can take a reply route (`ReplyRoute<ContainerEnd>`), and the actor sends the end
  through it, so a flow can own a container directly, for example with a `Step` request.

To decide in the design: the route next to or instead of today's watcher/notify path; one caller per container (as
for a flow run); the contract change of every container job type; a `Step` helper like `request_flow`.

## Out of scope

- Other actors' reply routes.

## Order

After `storable-values`. Before `actor-system-trait`.

## Impact

Crates: cicada-containers, cicada-actors.

The container actor (`crates/cicada-containers/src/actor`), its contract and `docs/reference/contracts`; maybe a
`Step` helper in `cicada-actors`. Docs handoff: the containers guide's actor part and the flows part of the actors
guide.

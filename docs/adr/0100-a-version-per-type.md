# 0100. A version per type

Date: 2026-12-12

## Status

Accepted for `type-versions` after its design review. Replaces the "Contract changes" row of the design questions
(strict contract-hash equality). Changes S8: an executor is eligible for a type's turns only with the registered
contract. Amended by [ADR 0114](0114-dev-starts-a-node-for-one-developer.md): a `dev` node replaces a contract that this
rule refuses. Amended by [ADR 0121](0121-a-replaced-host-checks-like-a-node-without-the-type.md): after a replace, an
older node also checks creates and sends like a node without the type. Adds to [ADR
0017](0017-contracts-ignore-descriptions-and-stores-refuse-foreign-databases.md) and [ADR
0037](0037-leasing-turns-outside-the-node.md).

## Context

A node starts only when its contract of a type is exactly the registered one, also for a new optional field that old
data reads fine without. The choices are a new type name, or stopping every node of the type and deleting its actors.
Eight releases between 2026-11-14 and 2026-12-08 changed the contract of a flow or a ready-made actor, and each asked
this of every consumer. Kubernetes gives each resource a version and lets a newer one take over.

## Decision

- A type has a `version` (≥ 1, `Actor::VERSION`, default 1) and a `base_version` (≥ 0, the version of what Cicada
  writes into the type, such as a flow's journal; 0 for an actor a host writes). The contract's JSON form holds them
  when they are not the default, and the hash is taken over that form, so every existing hash stays and a new version
  has a new hash.
- At registration, in the store's atomic step: an equal hash is registered already; no number lower and at least
  one higher replaces the registration; anything else is a conflict that names the rule. A
  start checks every type against the registry before it registers any, so one conflict leaves nothing replaced.
- A version is 1 to 2³¹−1 and a base version 0 to 2³¹−1; `Actor::VERSION` and `Actor::BASE_VERSION` set them.
- A claim, local or through `lease_turns`, admits an actor only when the claimer's hash for its type is the
  registered one, checked in the claim's statement; `next_due_at` leaves such actors out, so older nodes do not
  spin. After a replace, older executors finish their running turns and claim nothing more of that type; their other
  types go on.
- Raising a version is the author's promise that the new code reads every state and message of the older versions.
- Migration 13 adds both numbers to the type registry; existing rows read as 1 and 0.

## Consequences

A type's contract changes with a rolling upgrade: start nodes with the new version, then restart or stop the old
ones. Messages of the type wait while no executor with the registered hash runs. Going back to a lower version is not
possible without a backup. A running node of 0.33 does not check the hash in its claims, so every node runs 0.34
before any version is raised: 0.34.0 ships before the flows raise theirs (`flow-keep`). A worker over HTTP whose type was replaced leases nothing until it restarts, as today.
Whether a change is compatible stays the author's judgement; Cicada does not compare schemas.

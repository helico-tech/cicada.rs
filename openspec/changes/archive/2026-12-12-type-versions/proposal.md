# Proposal

## Why

A node starts only when its contract of a type is exactly the registered one, also for a new optional field that old
data reads fine without. The choices are a new type name or stopping every node of the type and deleting its actors.
Eight releases between 2026-11-14 and 2026-12-08 changed the contract of flows or of a ready-made actor, and each asked
this of every consumer that hosts the type; in 0.28.1 and 0.32.0 the stored data still decoded. It costs little while
Factory has no deployed node, and much after. Kubernetes gives each resource a version and lets a newer one take over.
The owner chose a version per type on 2026-12-12 (C1).

## What Changes

- An actor type has a version, 1 unless it says otherwise:

  ```rust
  impl Actor for InvoiceActor {
      const VERSION: u32 = 2; // raised because InvoiceState gained `due`, with #[serde(default)]
      // ...
  }
  ```

- At start a node compares its version and contract with the registered ones:

  | The node has | Today | Then |
  | --- | --- | --- |
  | The same contract | starts | starts |
  | A higher version | refused | starts, and its contract replaces the registered one |
  | A lower version | refused | refused: `billing.invoice: version 2 is registered, this node has 1` |
  | The same version, another contract | refused | refused: `raise VERSION, or give the type a new name` |

- Once version 2 is registered, a node with version 1 gets no new turn of that type. It finishes the turn it runs and
  goes on with its other types. So an upgrade is a rolling one:

  ```text
  node A (v1) runs   node B (v2) starts   A finishes its turn   A restarts with v2
  registered: 1      registered: 2        B has the type        both run it
  ```

- Raising a version is a promise of the author: the new code reads every state and message of the older versions.
- A contract carries a second number for the part Cicada writes into a type (a flow's journal), so Cicada can change
  it without a stop; the next change, `type-version-snapshots`, gives the ready-made actors and flows their numbers
  and makes the snapshot test ask for a raised version.
- A new ADR; it replaces the "strict contract-hash equality" line of the design questions.

## Decided

In the change loop on 2026-12-12, under the owner's standing yes; `design.md` holds the decisions. Split in two:
the snapshot check and the numbers of the ready-made actors and flows are `type-version-snapshots`.

## Out of scope

- Code that rewrites old states. `#[serde(default)]` and serde's own tools do this at the read.
- Deciding from the two schemas whether a change is compatible.
- A flow whose code changes the order of its steps: that still needs a new type name.
- The snapshot check and the versions of the ready-made actors and flows: `type-version-snapshots`, the next change.
- A worker over HTTP that leases its other types while one of its types has a newer version registered.

## Order

After `actor-child-key`. Before `type-version-snapshots`.

The owner moved this and `flow-keep` ahead of the projections on 2026-12-12: both come before the agent run of the
proposed ADR 0097 and before Factory moves to it, so that Factory wipes its stores once.

## Impact

Crates: cicada, cicada-axum, cicada-client, cicada-app, cicada-conformance.

A schema change (an appended migration), a change of S8 (who is eligible for a claim), additive fields in the API's type
view and in `PUT /types/{name}`, new contract fixtures, the CLI reference and the OpenAPI document. A new ADR. The
architecture, core, HTTP, operations and upgrade guides through the handoff.

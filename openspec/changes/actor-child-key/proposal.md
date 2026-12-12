# Proposal

## Why

With labels (`actor-labels`) a key no longer has to describe its actor, but it must still be stable: a turn that runs
again must reach the same child, so a random name is wrong. Today each host joins the parent's key and a name by hand,
so keys grow with each level, and several hosts write the same small hash function. The owner chose short keys on
2026-12-12 (N2).

## What Changes

- One pure function in the core gives a short, stable key for a child, from the parent's address and a name the
  parent chooses:

  ```rust
  // In a flow or in any turn: the same address and name give the same key.
  let run = FlowRun::<RunFlow>::named(step.address().child_key("triage-3"));
  // runs.run/7k2m9xq4c1ab instead of runs.run/sigrid-triage-monorepo-manual-543a2285-fafe3eb5
  ```

- It works for every ref. A child there is only one of, such as a run's fetch or its container, can keep its parent's
  key, as Factory does now: the type tells them apart.
- The rule for hosts, in the design guide: a thing from the business keeps its business key
  (`reviews.subject/monorepo-5924`); a piece of work that a parent starts gets a child key and labels.

## To decide

- The length: 12 characters of lower-case base32, 60 bits of a SHA-256 (my proposal). A create of a child that exists
  keeps the old one, so a collision would mix two pieces of work.
- The name of the function, and whether `FlowRun` gets a shorter way to call it.

## Out of scope

- A random key, as `generateName` in Kubernetes: a repeated turn would make a second child.
- Changing keys that exist. Cicada never chooses a key on its own.

## Order

After `actor-label-filter`. Before `type-versions`.

## Impact

Crates: cicada.

Additive public API. The design guide through the handoff.

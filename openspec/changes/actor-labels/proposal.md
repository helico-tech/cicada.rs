# Proposal

## Why

An address does four jobs today: it identifies an actor, says what it is about, says where it came from, and is the
only thing a listing can filter on. Factory packs all of it into the key. One of its Sigrid triages is three actors
with one key, `runs.run/sigrid-triage-monorepo-manual-543a2285-fafe3eb5` and the same under `runs.fetch` and
`runs.agent`, and its code cuts such a key up again to find the read it belongs to. ADR 0013 chose flat keys because
"the hierarchy bought almost nothing"; Factory's actors are up to four levels deep. Kubernetes keeps these apart: a
name identifies, labels describe and are queried, an owner says where it came from. Cicada has the name and the owner
(the parent, ADR 0019), not the labels. The owner chose labels on 2026-12-12 (N2).

## What Changes

- A create sets labels, name and value pairs, fixed for the life of the actor:

  ```rust
  let options = CreateOptions::new().label("workflow", "sigrid").label("repo", "monorepo");
  turn.create_with(&memory, &state, options)?;
  ```

- A child has its parent's labels and its own; its own value wins. An independent create inherits none.
- A flow's `Target` takes them: `Target::child(&run, &initial).label("finding", id)`.
- An outside create takes them too: `PUT /actors/{type}/{key}` with `"labels": {"repo": "monorepo"}`, and
  `cicada create actor runs.run/x --label repo=monorepo`.
- `cicada get actor` and `GET /actors/{type}/{key}` show them; filtering the listings by them is the next change,
  `actor-label-filter`.
- **BREAKING:** `ActorRecord`, `ActorSnapshot` and `ActorView` gain `labels`, and `CreateOptions` becomes
  `#[non_exhaustive]`, so struct literals and exhaustive patterns of them change.
- An appended migration adds the labels. An actor made before has none.
- A new ADR: what a name, a label and a parent are each for.

## Decided

The owner agreed the picks on 2026-12-12 (S, L1–L9); `design.md` holds them.

## Out of scope

- Changing a label after the create.
- Filtering the listings by labels: `actor-label-filter`, the next change.
- `TurnLog` printing the labels.
- Labels on messages and outcomes; a message already has headers.
- Filtering the change feed by label.

## Order

First in the line. Before `actor-label-filter`.

## Impact

Crates: cicada, cicada-axum, cicada-client, cicada-app, cicada-actors.

A schema change (an appended migration), additive HTTP fields and a remote-report field, a new fixture, the CLI
reference and the OpenAPI document. A new ADR. The core, HTTP and design guides through the handoff.

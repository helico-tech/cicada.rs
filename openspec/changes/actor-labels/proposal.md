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
- The actor listings take one or more labels, all of which must match, next to the prefix:

  ```text
  $ cicada get actors --label repo=monorepo --label finding=fafe3eb5
  ADDRESS
  runs.agent/7k2m9xq4c1ab
  runs.fetch/7k2m9xq4c1ab
  runs.run/7k2m9xq4c1ab
  ```

  ```text
  GET /actors?prefix=runs.run/&label=repo=monorepo
  ```

- **BREAKING:** `ActorRecord`, `ActorSnapshot` and `ActorView` gain `labels`, so struct literals and exhaustive
  patterns of them add the field.
- An appended migration adds the labels and the index for the filter. An actor made before has none.
- A new ADR: what a name, a label and a parent are each for.

## To decide

- The bounds: at most 16 labels on an actor; a name as a type name, a value of at most 100 characters (my proposal).
- Whether the prefix `cicada.` of a label name is kept for Cicada.
- A create of an actor that exists already keeps its labels, as it keeps its pin (my proposal).
- A child created by a node of the previous version inherits nothing: whether the upgrade needs a maintenance window.
- The wire of a create in a remote turn's report (`ActorCreateView`), and whether the fixtures for other workers change.
- Whether `TurnLog` prints the labels, so that a log line with a short key still says what it is about.

## Out of scope

- Changing a label after the create.
- Filters other than equality.
- Labels on messages and outcomes; a message already has headers.
- Filtering the change feed by label.

## Order

First in the line. Before `actor-child-key`.

## Impact

Crates: cicada, cicada-axum, cicada-client, cicada-app, cicada-actors.

A schema change (an appended migration), additive HTTP fields, the CLI reference and the OpenAPI document. The core,
HTTP and design guides through the handoff.

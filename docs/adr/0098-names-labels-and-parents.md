# 0098. Names, labels and parents

Date: 2026-12-12

## Status

Accepted for `actor-labels` after its design review. Adds labels next to the address of
[ADR 0013](0013-type-and-key-addresses.md) and the parent of [ADR 0019](0019-child-actors.md), and an appended
migration; the remote report of [ADR 0037](0037-leasing-turns-outside-the-node.md) gains an optional field. Every
guarantee stays as it is.

## Context

An address does four jobs: it identifies an actor, says what it is about, says where it came from, and is the only
thing a listing can filter on. Hosts pack all of it into the key. Factory keys a Sigrid triage
`runs.run/sigrid-triage-monorepo-manual-543a2285-fafe3eb5`, uses the same key under `runs.fetch` and `runs.agent`, and
cuts keys apart again to find the read they belong to. Its actors are up to four levels deep, so keys grow at each
level. Kubernetes keeps the jobs apart: a name identifies, labels describe and are queried, an owner reference says
where an object came from. Cicada has the name (the address) and the owner (the parent), not the labels.

## Decision

- **A name identifies.** The address (`type/key`) stays the identity: stable across retries, so that a repeated turn
  reaches the same actor. A key need no longer describe its actor.
- **A parent owns.** The parent (ADR 0019) says which actor's turn created it, and removing the parent removes it.
- **Labels describe.** An actor has up to 16 labels, name and value pairs set at its create and fixed for its life. A
  name follows the type-name rule (`[a-z][a-z0-9._-]*`, at most 100 characters); a value is 1 to 100 characters with
  no control character. Names starting with `cicada.` are for Cicada's own actors; nothing checks it.
- **A child inherits.** A child has its parent's labels and its own; its own value wins. The store merges them at the
  commit from the parent's stored row, so local turns, workers over HTTP and flows get the same result. More than 16
  after the merge rejects the commit, whether the child exists or not. An independent create inherits nothing.
- **An actor that exists keeps its labels**, as it keeps its pin (ADR 0052). Two creates of one address in one turn
  with different labels are invalid.
- **Wire.** `labels` is a JSON object of name to value: optional on a create (`PUT /actors/{type}/{key}` and
  `ActorCreateView` of a remote report), left out when empty, and always written on `ActorView`.
- **Storage.** Migration 11 adds `actors.labels` (`jsonb` on PostgreSQL, JSON text on SQLite), `{}` by default.
- A node's `label` (ADR 0048) is another thing: one display string of a node's configuration.

## Consequences

Hosts give work short keys and describe it with labels; the listing filter follows in `actor-label-filter`. The
migration is additive: a node of version 10 that keeps running creates actors without labels, so a child it creates
during a rolling deploy inherits nothing. An older server refuses a remote report with labels, so servers are upgraded
before workers that send them. Labels cannot change; a host that needs a changing fact keeps it in state. `TurnLog`
does not print them: the claim and the lease body do not carry them.

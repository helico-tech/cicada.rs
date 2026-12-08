# 0094. An actor keeps the time of its last turn

Date: 2026-12-08

## Status

Accepted for `actor-last-turn`. Adds a field to the actor views and state rows of
[ADR 0033](0033-listing-actors-with-state.md) and an appended migration; the change hints of
[ADR 0034](0034-actor-change-hints.md) and every guarantee stay as they are.

## Context

A dashboard shows when each actor last ran a turn. The store keeps no such time on the actor: a host reads every
outcome of each actor and takes the newest `finishedAt`, one request per actor. That answer goes with the outcomes:
the retention sweep, `Retention::REMOVE_ON_DONE` and `Keep::last` remove or hide them, a retried attempt writes none,
and a cancel of a pending message or a purge writes one without a turn. Every commit of a turn already updates the
actor's row, to release its lease; a turn that does not commit only gives its lease back or loses it, and the next
claim counts a lost claim.

## Decision

- The actor row gets `last_turn_at`: the store time of the latest commit of the actor's own turn, set in the statement
  that releases the lease, equal to the `finishedAt` of the outcome that commit writes. Done, failed, cancelled,
  rescheduled and claim-limit commits count, from a node or through `POST /leases/complete`. Claims, renewals,
  releases, lost claims, fenced or rejected commits, cancels of pending messages, purges, pauses and other actors'
  turns do not; a turn that pauses, resumes or purges its own actor commits, so it counts. A claim-limit failure
  counts though no handler ran: the time is that of the latest commit of a turn. A stop removes the row; a new life
  of an address starts with none, also when one commit deletes and creates it, as a supervisor's restart does.
- An appended migration 10 adds the nullable column `actors.last_turn_at` on SQLite and PostgreSQL, without a backfill
  or an index. Existing actors have none until their next turn. It is additive: schema-9 nodes name their columns and
  keep running, and their turns leave the time as it was; a schema-9 binary refuses the migrated store.
- `ActorRecord`, `ActorSnapshot` and `ActorView` gain `last_turn_at: Option<Timestamp>`, on the wire `lastTurnAt`
  after `pinnedTo`: always written, `null` for none; a view without it reads as none. `GET /actors/{type}/{key}` and
  `GET /actors/states` carry it; `GET /actors` stays address-only.
- No change hint is added: a commit that writes no state still publishes nothing.
- Not chosen: `GET /outcomes` for one address, newest first, over a new index (one request per actor, lost with the
  outcomes); the claim time (claims that never commit would count, and a remote completion does not carry it); a
  backfill from outcomes (slow, and a time that looks exact and is not).

## Consequences

- A dashboard reads every actor's last turn time from the state listing, one store read per page, for the actor's
  whole life and whatever the retention.
- A breaking Rust release: struct literals and exhaustive patterns of the three structs add the field. The HTTP field
  is safe for readers in both directions, but a new client cannot tell an older server from an actor without a turn.
- Until the old nodes stop, their turns do not move the time, and a schema-9 node's restart in one commit on
  PostgreSQL keeps the old life's time. A view kept up by change hints can show an older time;
  read the actor again.
- Each commit writes one more column, in a statement it runs anyway.

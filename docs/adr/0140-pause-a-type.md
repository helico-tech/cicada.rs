# 0140. Pause a type

Date: 2026-12-27

## Status

Accepted (2026-12-27, task M15; the owner agreed to the change of S8 on 2026-12-26). Builds on
[ADR 0015](0015-operator-actions.md), whose pause of one actor stays as it is, and on
[ADR 0100](0100-a-version-per-type.md), whose check of the registration in the claim it extends. The database moves to
version 28. **Guarantee S8 changes**: it now speaks of an actor that is not paused and whose type is not paused.

## Context

In an incident an operator wants to stop everything of one kind: a remote service is down, or a deploy of a handler was
wrong. Only one actor at a time could be paused. That took a call per actor, and an actor that was created after the
last call went on. The other way, to stop every node that hosts the type, also stops their other types.

## Decision

- **A type has a flag of its own**, `actor_types.paused`. The statement of the claim reads it from the row in which it
  already checks the registered hash. So it holds for every path to a turn, on a node and on a worker over HTTP. An
  actor that is created during the pause is held by it too, as nothing is written to actors.
- **It stops claims and nothing else.** Messages queue up, creates and sends are accepted, and a turn that runs ends and
  commits. `next_due_at` leaves the type out, so a node does not spin on work it cannot claim.
- **Once the pause has answered, no turn of the type starts.** On PostgreSQL a claim can have read the flag just before
  the pause and commit just after it. So every claim holds an advisory lock of the schema, shared, until it ends. The
  pause first commits the flag and then takes that lock exclusive once, which waits for the claims under way. Their
  turns are in the list of running turns when the pause answers. The claim takes the lock in the statement that reads the
  clock, so it needs no round trip more. On SQLite writes take turns anyway.
- **The wait has an end.** A node that froze in the middle of a claim keeps the lock, and new claims queue behind the
  pause. So after 5 seconds the pause gives up. The flag stays set. The API answers `503` with a problem type of its
  own, `claim-under-way`, whose detail says that the type is paused and that a turn may still start. The texts of other
  store failures stay hidden. In Rust the cause of the `StoreError::Unavailable` is a `ClaimUnderWay`. Pause again to
  wait again. A resume waits for no claim.
- **A pause does not wait for creates.** What creates an actor locks the registration with `FOR KEY SHARE`, where it took
  `FOR SHARE`. That holds off a removal and a new contract, which lock with `FOR UPDATE`, as before, and not the
  update of the flag. Else a busy stream of new actors would hold up the pause, in the incident that it is for.
- **The flag of an actor is another flag.** The pause of a type does not set it and the resume does not clear it: an
  actor runs when neither is set. `paused` of an actor, the filter `paused=true` and the counts of `GET /stats` go on
  to mean its own flag.
- **The pause belongs to the registration.** A new contract of the type keeps it, so that a deploy in an incident does
  not end it. Removing the type removes it. A type that is not registered cannot be paused (`404 no-such-type`).
- **`POST /types/{name}/pause` and `/resume`** need the scope `operator`, answer `204` and can be repeated. `TypeView`
  has `paused`. The commands are `pause type NAME` and `resume type NAME`; an address always has a `/`, so they do not
  collide with `pause TYPE/KEY`.
- **A resume wakes the nodes at once**: the dispatch loop of the node that serves it, and with PostgreSQL a
  notification with the name of the type for the others.

S8 stays a promise of liveness: once the type is resumed, its actors are claimed as before.

## Consequences

- **The pause holds only once every node is new.** The claim of an older node does not read the column. It goes on
  with the type.
- Migration 28 adds a column with a default to a table with one row per type. It is additive and takes no time.
- A claim reads the flag in the row per type that it read before. The lock costs it no round trip. Measured on
  PostgreSQL 17 in a container: about 10 µs of server time with 8 connections, and 0.1 ms with 96 that do nothing else,
  where the server still gave 140,000 such statements per second. Whole turns, a claim and a commit, went from 895 to
  853 per second with 8 at once, from 1236 to 1217 with 32 and from 1470 to 1484 with claims of 16. The runs of one
  kind differed by more than that.
- **On PostgreSQL a large backlog of a paused type makes claims slower.** The index `actors_due` is in the order of time,
  over all types, so a claim of another type walks past the due actors of the paused one: with 950,000 of them it took
  9 ms on a fresh index and 58 to 67 ms on a used one, in place of 0.1 ms. Every node walks past them, also one that
  hosts only other types; it still works, only slower. An actor that is paused by itself is not in that index, so
  pausing those actors too is the way out. SQLite has the type first in its index and skips them.
- Work of a paused type is still due. It counts in `due` and `oldestDue` and is in the list of overdue messages, so an
  alarm on these goes off during a long pause. `get types` says why.
- A pause of `cicada.permits` or of another shared actor also holds the flows of other types that wait for it.
- On SQLite another process that has the file open finds the resumed work at its next poll, as with every other write.

## Not chosen

- Set the flag of every actor of the type: many writes, a race with creates, and no way to know which actors were paused
  before.
- A list of paused types in each node's settings: it needs a restart, and a node that misses it goes on.
- Pause by a prefix that also holds new actors: the claim would have to compare every address with a list.
- `paused` of an actor that is true for either reason: a resume of the actor would then seem to do nothing.

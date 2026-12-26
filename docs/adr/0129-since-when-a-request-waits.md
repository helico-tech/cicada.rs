# 0129. The pools say since when a request waits or holds

Date: 2026-12-26

## Status

Accepted (task M10; the owner agreed to the design of the management API on this date). Adds to
[ADR 0058](0058-a-ready-made-permit-pool.md), [ADR 0068](0068-asks-in-the-placement-pool.md) and
[ADR 0028](0028-the-ready-made-actors.md). No database schema changes.

## Context

The state of a pool shows who holds and who waits, but not since when, so a screen cannot say how long a run has been
in the queue. The dead letters can only be discarded one at a time. And a TypeScript program that sends to a ready-made
actor writes its messages without a check by the compiler.

## Decision

- `PermitHolder`, `WaitingRequest`, `PlacementHolder` and `PlacementAsk` have the optional field `since`: the store time
  of the turn that granted or queued the entry. A request that waited first gets a new `since` at its grant. The later
  turn that tells the holder, and a repeated request, leave it as it is.
- An entry that an older version wrote has no `since`, and the pool makes none up.
- The dead letters take `DiscardAll { before? }`: it forgets the letters whose `recordedAt` is earlier than `before`,
  and every letter without it.
- `cicada.permits` and `cicada.placement` go to version 3, `cicada.dead-letters` to version 2. The new fields are
  optional, so every saved state still decodes and stays in place.
- The npm package has the entry `@helico-tech/cicada/actors`: typed references of the ready-made actors, written by its
  own generator from `docs/reference/contracts`, with the names they have in Rust. A test compares them with the
  contracts.

## Consequences

- When the first new node that hosts a type starts, older nodes claim no more turns of it (ADR 0100).
- Code that builds one of the four entries itself names one more field.
- A node of this version also starts against the registration of the dead letters of 0.16, which version 0.17 refused.
  The letters stay in place.

## Not taken

- **Two times for a holder**, when it was queued and when it was granted. A screen asks how long an entry is where it is
  now.
- **Routes of the pools' own.** They would repeat a contract by hand; the state and a send are enough.
- **A redrive of every letter.** `POST /messages/bulk-retry` does it, with paging.

# 0111. A flow withdraws its request from a pool

Date: 2026-12-24

## Status

Accepted (A16, 0.41.0). Adds a message to [ADR 0091](0091-a-flow-as-the-caller-of-the-pools.md) and raises the version
of both pool types ([ADR 0100](0100-a-version-per-type.md)). No guarantee changes.

## Context

A cancelled run sent the pool a `Cancel` and waited for the answer to its original request. The pool answered only a
request in its queue. A request that had failed at the pool, for example on a store error, was not there: it waited
for its retry in the pool's mailbox. The `Cancel` then did nothing, and the run stayed `cancelling` until the retry was
granted: for ever with a paused pool, or when every attempt failed.

## Decision

- `PermitsMsg::Withdraw { request, reply }` and `PlacementMsg::Withdraw { holder, reply }` name the request by its reply
  route: the run and the id of its request message. The pool always answers that request, in the same commit:
  - a waiting request leaves the queue: `cancelled`;
  - a holder: `granted` with its number, again if it was told before;
  - a request the pool does not know: `cancelled`, and `Turn::cancel` ends the request message when it still waits in
    the pool's mailbox.
- No request can follow its `Withdraw`. A pool runs one turn at a time and the request was sent first, so it was
  handled, has failed for good, or waits in the mailbox, where the commit of the answer ends it.
- The route decides, not the request ID, so a run that repeated the ID of another run never gets the other's grant. The
  route is in the message and not taken from its sender, because an operator's `Withdraw` has none.
- `Cleanup::give_back` sends `Withdraw` where it sent `Cancel`, under the same journal ids, and waits on the same
  request. A journal keeps no message type, so older cleanup journals replay. `Step::reply_to` gives the route to
  hand-written code.
- `Cancel` stays as it is, for an actor that is no flow run: it needs no answer.
- An operator may retry a failed request after its run ended. A run that keeps `cancelled` for a request gives a later
  grant for it back with a `Release`, as it does for a request it did not make.
- `PermitsActor` and `PlacementActor` have version 2.

## Consequences

- A cancelled run ends whatever the pool did with its request, and the pool keeps nothing for it.
- A cancelled run still waits while the pool's mailbox is paused, or when the `Withdraw` itself fails on all its 7
  attempts; an operator resumes the pool, or retries the `Withdraw`.
- A withdrawn request message may end with the outcome `cancelled`.
- A run that an earlier release left waiting is ended by an operator's `Withdraw`
  ([upgrading](../how-to/upgrading.md#upgrade-to-0410)).

## Rejected

- A cancel with an answer of its own, beside the original request: the request is still handled later and may wait in a
  paused pool for ever, and the cleanup journal changes.
- A pool that remembers the requests it cancelled: state that grows and needs a time limit.
- An optional route on `Cancel`: it breaks every place that builds one, and gives one name two meanings.

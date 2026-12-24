# A16 — A cancelled run ends when its pool has not seen its request yet

Source: the builder of A05, confirmed with a throwaway test, and the reviewer of A05, 2026-12-24.

## Problem

A flow run that waits for a permit or a place is cancelled. Its cleanup calls `Cleanup::give_back`
(`crates/cicada-actors/src/flow/pools.rs`), which sends the pool a `Cancel` and then waits for the answer to the
original request.

The pool answers that request `cancelled` only when it stands in the queue (`PermitsMsg::Cancel` in
`crates/cicada-actors/src/permits.rs`; the same in `placement.rs`). The `Cancel` can come first: the request failed at
the pool, for example on a store error, and waits for its retry. The pool then ignores the `Cancel` and the request
is handled later as if nothing had happened.

- The pool is full: the run stays `cancelling` until a permit comes free for a request nobody wants.
- The pool is paused (capacity 0), or the request fails on all its 7 attempts: the run stays `cancelling` for ever.

`docs/guide/actors.md` describes the first case only.

## Change

`give_back` must not depend on the pool ever handling the original request. One way, for the design to confirm or
better:

1. A cancel that asks for an answer (a reply route, as `AcquireWithReply` has). The pool answers it in its commit:
   `cancelled` when the request waited or is unknown, `granted` with the number when the request holds a permit.
2. `give_back` waits on that answer instead of on the original request, and releases a grant.
3. When the original request is handled after that, the pool may grant it to a run that has ended. Since A05 an
   ended run gives back a grant it did not ask for; check that this covers it, for a grant given at once and for one
   from the queue. A run that was deleted meanwhile is covered by the watch.

A run that is already in its cleanup when the node is upgraded must still replay its cleanup journal.

## Done when

- [ ] Tests, for permits and for places: the request fails at the pool and waits for its retry, the run is cancelled,
      and it ends `cancelled` with a full pool, with a paused pool, and when the request never succeeds.
- [ ] In each of them the pool holds and queues nothing for the run at the end.
- [ ] A cancel of a request in the queue, and one that crosses a grant, end as they do today.
- [ ] A cleanup journal written before the change replays.
- [ ] The guide, the rustdoc examples of `PermitsMsg::acquire_with` and of its counterpart for places, the changelog
      and the contracts in `docs/reference/contracts/` say what is true now.

## Check

```sh
cargo test -p cicada-actors --all-features --test permits
cargo test -p cicada-actors --all-features --test placement
cargo test -p cicada-actors --all-features flow
```

## Out of scope

- Which failures of a grant notice are sent again (A05).
- Actors that are no flow run: they get no answer to a cancel today and need none.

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

- [x] Tests, for permits and for places: the request fails at the pool and waits for its retry, the run is cancelled,
      and it ends `cancelled` with a full pool, with a paused pool, and when the request never succeeds.
- [x] In each of them the pool holds and queues nothing for the run at the end.
- [x] A cancel of a request in the queue, and one that crosses a grant, end as they do today.
- [x] A cleanup journal written before the change replays.
- [x] The guide, the rustdoc examples of `PermitsMsg::acquire_with` and of its counterpart for places, the changelog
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

## Design

A new message, `Withdraw`, next to `Cancel` in both pools. It names the run's request by its reply route, so the pool
can end the request wherever it is, and it is always answered.

### As a user writes it

With the helpers nothing changes: `cleanup.give_back("permit").await` ends in every case. Hand-written code sends
`Withdraw` where it sent `Cancel`:

```rust
async fn give_back(cleanup: &mut Cleanup, id: &str) -> HandlerResult {
    let pool = Permits::named("agent-runs");
    let Some(permit) = cleanup.main_request::<PermitNotice>("permit")? else { return Ok(()) };
    let notice = match cleanup.main_reply(&permit)? {
        MainReply::Open => {
            let reply = cleanup.reply_to(&permit); // new: the route a target answers `permit` through
            cleanup.send("withdraw", &pool, PermitsMsg::Withdraw { request: id.into(), reply }).await?;
            cleanup.wait("withdrawn", &permit).await?
        }
        MainReply::Replied(notice) => notice,
        MainReply::Closed => return Ok(()),
    };
    // a `granted` notice is released, as today
}
```

New public items: `PermitsMsg::Withdraw`, `PlacementMsg::Withdraw`, `Step::reply_to(&Request<T>) -> ReplyTo<T>`.

### On the wire

`{"type":"Withdraw","request":"r1","reply":{"run":"agent/r1","request":"m1"}}`; placement has `holder` for `request`.
`m1` is the message id of the original request. In one commit the pool:

| It finds the route | It does | It answers `m1` |
| --- | --- | --- |
| in the queue | takes it out | `cancelled`, as `Cancel` does |
| holding a permit or place | marks it as told | `granted` with its number (and node), again if it was told |
| nowhere in its books | cancels message `m1` when it still waits in the pool's own mailbox, with `Turn::cancel` | `cancelled` |

The last row is the fix. A pool runs one turn at a time and `m1` was sent before the `Withdraw`, so `m1` was handled,
ended failed, or waits for its retry. The cancel is in the commit of the answer, so no late request can follow: nothing
is granted to the ended run, and nothing waits for it in a paused or full pool. The lookup is by route, not by ID, so
a run that reused the ID of another run gets `cancelled`, never the other run's grant.

`give_back` sends `Withdraw` in place of `Cancel` under the same ids, `{id}:cancel` and `{id}:wait`, and waits on the
same main request. The journal keeps no message type, so a cleanup journal written before the change replays as it is.
A run the old release left stuck in that wait is freed by an operator who sends the `Withdraw`; the upgrade guide says
how.

**The late grant (point 3 of Change).** A05 does not cover it: it gives back a grant for a request the run did *not*
make, and here the run made it. One way is left for it to come: an operator retries the failed `m1` after the run has
ended. So a run that kept `cancelled` for a request and then gets a grant for it gives that back too. The copy may
wait in the queue until then.

### What breaks

- The contracts of `cicada.permits` and `cicada.placement` get a new hash. Both actors get `VERSION = 2` (ADR 0100), so
  a rolling upgrade works: the first new node replaces the registration and old nodes stop claiming the pools.
- Rust code with an exhaustive match on `PermitsMsg` or `PlacementMsg` needs an arm. `Cancel` stays as it is.
- A withdrawn request that waited for its retry ends with the outcome `cancelled`, not `done`.
- No flow contract, guarantee or schema changes. A new ADR 0111 records the message, as the pools' wire changes.

### Not taken

- The brief's way, a cancel as a new request with its own answer: the original request is still handled later and
  queues for ever in a paused pool, and the cleanup journal changes shape.
- The pool remembers cancelled IDs and refuses them later: state that grows and needs a time limit.
- The run cancels its own request message: `Turn::cancel` reaches only the actor's own mailbox, and the pool may be
  running it.
- A plain `Cancel` that also cancels a message with the request's ID: no route to answer, and only the helpers use the
  message id as the ID.
- The sender of the message as the route: an operator's retry of a failed `Withdraw` carries no sender.
- An optional `reply` field on `Cancel`: it breaks every place that builds a `Cancel`, and one name with two meanings.

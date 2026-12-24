# A05 — A flow that waits for a permit survives a failed store call

Source: audit 2026-12-24, finding 8, and one of the smaller findings. Confirmed by reading; not run.

## Problem

`take_permit` and `take_place` (`crates/cicada-actors/src/flow/pools.rs:114`, `:161`) send the pool a request and
wait for its answer with no deadline. A flow's sends carry an id and a correlation id but no retry policy
(`crates/cicada-actors/src/flow.rs:3888-3908`, `SendOptions::new()`).

- One failed store read in the pool's turn ends that request `failed`. Nobody tells the flow: it waits for ever.
  The comment at `permits.rs:725-745` expects "the retry policy of the incoming message" to try again; there is none.
- The run's cancel then waits too: `Cancel` for a request the pool does not know answers nothing
  (`permits.rs:578-592`).
- When a grant cannot be delivered, `undelivered` (`permits.rs:846-880`) frees the holder whatever the cause. For a
  store error the holder may be alive and working.
- A late request from a deleted run is granted to the new run at the same key, which never asked: the flow's
  `accept` ignores a reply it does not know (`flow.rs:3764-3782`), and the pool keeps a holder that never releases
  (`permits.rs:568-574`, `:731-741`).

## Change

1. The messages that the pool steps send (`take_permit`, `take_place`, `release`, `give_back`) carry
   `retry_policy()` (`crates/cicada-actors/src/supervisor.rs:293`).
2. In `undelivered`, free the holder only when the grant was refused or its target is gone, not for a store error.
   Use the `FailureCause` the notification carries.
3. A flow that receives a grant for a request it does not know sends the release back.

Check `placement.rs` for the same three faults and fix them the same way.

## Done when

- [ ] A test on virtual time: the pool's turn fails once with a store error while a flow takes a permit; the flow
      gets its permit after the retry.
- [ ] A test: the same failure, then the run is cancelled; the cancel completes.
- [ ] A test: a grant that could not be delivered because of a store error keeps its holder; one that was refused
      frees it.
- [ ] A test: a run is deleted while its request waits, a new run starts at the same key, the old request is
      granted, and afterwards the pool has no holder for it.
- [ ] The same cases pass for `take_place`.

## Check

```sh
cargo test -p cicada-actors --all-features permits placement pools
```

## Out of scope

A retry policy for every send of a flow: that is K03.

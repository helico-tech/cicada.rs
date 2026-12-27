# T17 — A deploy with a changed contract gets through while actors are created

Source: the review of M15, 2026-12-27. There the pause of a type waited behind the locks that creates take on the row of
the type: 12.9 s with 32 senders to new actors, and past the socket timeout of 30 s with 64. A registration takes a
lock that conflicts with the same creates. This was reasoned from the code, not measured.
Read first: `register_in`, `type_def_in`, `first_state`, `create_in` and the creating commit in
`crates/cicada-core/src/store/postgres/store.rs`; ADR 0100; ADR 0140, and how M15 lets a pause wait for the claims.

## Problem

On PostgreSQL a node that starts with a changed contract takes `FOR UPDATE` on the row in `actor_types`. Every create
of an actor of that type holds a share lock on that row to its commit. New sharers join those that are there and pass a
waiting writer, so under steady creates the registration may wait until its socket timeout, and the node does not
start. A node whose contracts did not change takes no lock and is not touched by this.

## Change

- Measure first: `App` or `ActorSystem` with a changed contract that starts while 8, 32 and 64 senders each send to new
  actors of the type. If it always gets through within a second or two, write the numbers into the report, change
  nothing and say so.
- If it starves: let it through, in the smallest way that keeps what ADR 0100 promises: of two registrations the higher
  numbers end registered, and an actor is created with the state and the contract that belong together. The same for
  `remove_type`, if it costs nothing more; that one is an operator's and can be tried again.
- A send to an actor that exists takes no such lock and must not get one.

## Done when

- [ ] The report has the numbers before and after.
- [ ] If something changed: a test on PostgreSQL in which a registration gets through while creates go on without a gap,
      and one that a create and a replace at the same time leave state and contract that fit.
- [ ] If something changed: creates per second before and after, and a line in `CHANGELOG.md`.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada-core
```

## Out of scope

SQLite, which has one writer at a time.

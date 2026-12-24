# A15 — A delete of a large tree does not depend on the way to PostgreSQL

Source: the gate run on `a2003ab5`, 2026-12-24, and the builder of A01. The gate stops at the workspace tests on one
test. It is built before the other tasks of the core: until it lands, a gate passes here only on a quiet machine.

## Problem

`tests::postgres::store::a_delete_of_a_tree_of_40000_actors_takes_a_bounded_number_of_locks`
(`crates/cicada/src/tests/postgres/store.rs:425`) fails at `:476`:

```text
Err(Unavailable("A transaction took longer than the socket timeout of 30s"))
```

`remove_tree` (`crates/cicada/src/store/postgres/store.rs:1053`) removes the actors of a tree one by one, each with two
statements: the `SELECT` of its mailbox (`purge_mailbox`, `:1345`) and its `DELETE`. A tree of 40,000 actors costs
80,000 round trips inside one transaction, and a transaction may take 30 seconds. So it works only while a round trip
takes less than 0.375 ms.

Measured on this machine, where PostgreSQL runs in Colima and the gate and three builders share it: 0.65 ms from the
host (52 s for the tree), 0.037 ms inside the container. A quiet machine is just fast enough; the gate on `db81a1e2`
passed this test. The server is idle while the delete runs: the time is all spent on the way.

Users have it too: on a database one millisecond away, no tree of more than about 15,000 actors can be deleted, and
each try holds the locks of the whole tree for 30 seconds before it fails.

## Change

1. `remove_tree` reads the pending messages of the whole tree with one statement (`actor_address = ANY ($1)`, in the
   order of the mailbox per actor) and deletes the actors with one statement. Split the lists into parts of a fixed
   size if one statement would hold too much; the number of statements then follows the size of the tree divided by the
   part, not the tree.
2. The outcomes of the purged messages, the hints of the change feed and the count that `remove_tree` returns stay as
   they are.
3. Look at the other loops over a tree in the same transaction (`:1149` is one) and at what a stopping turn runs
   (`:2914`, `:2994`): a round trip per actor there has the same fault. A round trip per watch or per notice may stay.
4. SQLite and the memory store have no round trips; leave them alone.

## Done when

- [ ] The test passes with the gate and other builders at work, well inside the 30 seconds. Give its time before and
      after in the report.
- [ ] A test holds the number of statements, or the round trips, of a delete to a bound that does not grow with every
      actor, and does not depend on the speed of the machine. The index scans that `pg_stat_xact_user_tables` counts for
      `actors` and `messages` are one way to see it.
- [ ] A tree whose actors have pending messages still gives each message its `purged` outcome and returns their number.
- [ ] The conformance suite passes on PostgreSQL unchanged.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada --lib postgres
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada --lib conformance
```

## Out of scope

- The statements per purged message (`finish`): a tree with very many pending messages stays slow. Say in the report
  what it would take.
- The socket timeout itself.

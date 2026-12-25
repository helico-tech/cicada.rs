# A30 — One broken answer when a test connects to PostgreSQL does not fail the run

Source: the gate on `4bcb34ce` and the builder of A23, 2026-12-24.

## Problem

Two runs of the tests failed on one of thousands of connections to PostgreSQL:

```
test database reachable: Protocol("unexpected response from SSLRequest: 0x00 (sqlx_postgres::connection::tls:109)")
```

Each time it was a plain connection of the test harness (`crates/cicada/src/tests/postgres/common.rs`, `connect`), and
each time PostgreSQL's log had nothing. On this machine the port 55432 is forwarded into Colima's virtual machine, so
the broken answer most likely comes from the forwarder; that is not proven. It makes a gate red that has nothing wrong.

## Change

1. The harness tries again, a few times and briefly, when a connection fails before PostgreSQL answered: a refused, reset
   or garbled connection. An error of PostgreSQL itself (a wrong password, no such database, too many connections) fails
   at once, as now. One helper, used wherever the tests of this crate open a plain connection.
2. Look at what the store does with the same error: `PostgresStore::connect` and a connection that the pool opens later.
   A `Protocol` error at connect must count as "PostgreSQL is not reachable now", which callers try again, and not as a
   fault that stops a node. `crates/cicada/src/store/postgres/error.rs` has the mapping. If it does already, a test pins it.

## Done when

- [x] A test with a small listener that answers one byte `0x00` to the first connection and passes the next ones on: the
      harness connects.
- [x] A test: the store's error for that answer is the one that callers try again.
- [x] A wrong password still fails at once.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada --all-features postgres
```

## Out of scope

Colima and its settings. The other crates' tests: say in the report if they connect in the same way.

# A41 — One broken answer when the pool opens a connection does not fail the call

Source: the gate on `d447720e`, 2026-12-25. A30 did the same for the first connection.

## Problem

One of 2,174 tests of `cicada` failed, and with it the gate, for the third time on this fault:

```
crates/cicada/src/tests/conformance/env.rs:228: called `Result::unwrap()` on an `Err` value:
Unavailable(Protocol("unexpected response from SSLRequest: 0x00 (sqlx_postgres::connection::tls:109)"))
```

The store was open; its pool opened one more connection for a call, and the port that Colima forwards gave a broken
answer. PostgreSQL's log has nothing. sqlx's pool tries again only when a connection is refused; a reset or a garbled
answer ends the call as `StoreError::Unavailable`. A30 made the tests try again when they connect or open a store, and
left out the connections that the pool opens later.

## Change

In `PostgresStore` (`crates/cicada/src/store/postgres/store.rs`), where a call takes its connection from the pool: when
that fails because a connection could not be made (`sqlx::Error::Io` or `sqlx::Error::Protocol`), try again a few times
and briefly, within the time that a call waits for a connection today. Nothing has been sent at that point, so no
statement runs twice. An error of PostgreSQL itself and a pool that timed out end the call at once, as today.

Look at the pool's other user, the listener (`listener.rs`): it may have its own way to connect again; leave it if so.

## Done when

- [x] A test with the relay of A30 (`RoundTrips::break_next`): a call on an open store whose next new connection gets a
      broken answer succeeds. It fails without the change.
- [x] A test: when every connection is broken, the call still ends as `StoreError::Unavailable`, and in bounded time.
- [x] A wrong password and a missing database still fail at once.
- [x] `docs/operations.md` or `docs/architecture.md` says it where they describe a database that cannot be reached, if they do.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada --all-features postgres
```

## Out of scope

A connection that breaks while a statement runs: the caller decides there, as today. SQLite. Colima and its settings.

# A03 — Store: the keep-last trim, an index for one actor's outcomes, cancelled SQLite reads

Source: audit 2026-12-24, findings 10, 11 and 12. The costs were measured on a scratch SQLite database with the
`sqlite3` command, not through Rust, and not on PostgreSQL.

## 1. `Keep::Last` slows every commit of its actor

After a message kept with `Keep::Last(n)` ends, an UPDATE hides the records beyond the newest `n`
(`crates/cicada/src/store/sqlite/store.rs:1034-1058`, `store/postgres/store.rs:1315-1334`). The hidden rows keep
`keep_last = 1`, so they stay in the index that UPDATE reads, for the 7 days until the sweep removes them. One
message every 10 seconds is 60,480 rows read on each commit: 28 ms measured, against 0.06 ms with the hidden rows out
of the index. On SQLite that is the single writer, so every actor of the node waits.

**Change.** Set `keep_last` to false in the same UPDATE's SET, on both backends. No migration. First grep every
reader of `keep_last`: nothing else may need it on a hidden row.

## 2. Listing one actor's outcomes reads all outcomes

The listing (`sqlite/store.rs:1956-2004`) filters with `substr(actor_address, 1, ?) = ?`, and no index starts with
the address (`sqlite/schema.rs:116-124`). The terminal UI asks for one actor's outcomes every 2 seconds
(`crates/cicada-app/src/tui/fetch.rs:197`). For a quiet actor the query walks the whole 7-day window: 0.4 s measured
over 3.0 million rows, holding one of SQLite's reader connections.

**Change.** An appended migration on both backends: an index on `outcomes (actor_address, finished_at, message_id)`.
On SQLite, give the query a range on `actor_address` that the index can use for a prefix, next to or in place of the
`substr`. Check the PostgreSQL query the same way.

## 3. A cancelled SQLite read keeps its snapshot open

When the caller of a read goes away, `Reader::drop` (`sqlite/store.rs:243-264`) puts the connection back with its
read transaction open; the rollback happens only at that connection's next `begin` (`sqlite/conn.rs:58-72`).
`read()` takes connections from the top of a stack (`sqlite/store.rs:554-570`), so one at the bottom may not be used
again for a long time. Until then SQLite cannot checkpoint past its snapshot and the write-ahead log grows: 207 MB
after 50,000 commits in the experiment, against 0.9 MB.

**Change.** Roll back when a reader is dropped with a transaction open; if that cannot be done in `drop`, take
readers in rotation (`VecDeque`, `pop_front`) so that every connection is reused soon.

## Done when

- [ ] A SQLite test: after `n + 50` messages kept with `Keep::Last(n)`, at most `n` rows of that actor carry the
      flag, and the conformance tests of `Keep::Last` pass on every store.
- [ ] A SQLite test: `EXPLAIN QUERY PLAN` of the listing for one actor names the new index. On PostgreSQL the
      migration applies and the conformance suite passes.
- [ ] A SQLite test: a read future is dropped part way, and afterwards no read transaction is open, shown by
      `PRAGMA wal_checkpoint(TRUNCATE)` reporting nothing busy.
- [ ] A database of 0.40.2 opens after the migration and keeps its outcomes.

## Check

```sh
cargo test -p cicada --all-features
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada --all-features conformance
```

## Out of scope

The retention window. The polling of the terminal UI.

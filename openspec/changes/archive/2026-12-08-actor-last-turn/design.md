# Design

Factory's dashboard shows when each actor last ran a turn; today it reads every outcome of each actor to find the
newest. This change keeps that time on the actor row and serves it with every actor view. A wire format and a schema
change, so an ADR: [ADR 0094](../../../docs/adr/0094-an-actor-keeps-the-time-of-its-last-turn.md); no guarantee
changes. A breaking Rust release (0.33.0): three public structs gain a field.

## Decisions

1. **Option A: a time on the actor, not a newest-first outcome query.** Every commit already updates the actor's row to
   release the lease; it sets one more column there, so a turn costs no extra statement. `GET /actors/states` (ADR
   0033) then gives a dashboard every actor's time in one store read per page; the address-only `GET /actors` stays as
   it is. Not taken: B, `GET /outcomes` for one address, newest first, with a limit and a new `(actor_address,
   finished_at)` index (a migration too): one request per actor, and empty or wrong once outcomes go: the 7-day sweep,
   `Retention::REMOVE_ON_DONE` and `Keep::last` remove or hide them, a reschedule writes none, and a cancel of a pending
   message or a purge writes one without a turn.

2. **Every commit of the actor's own turn sets it, to the commit's store time.** What the store writes today:
   - a turn that ends (done, failed, a running turn an operator cancelled, a claim-limit failure): one fenced `commit`
     with an outcome whose `finishedAt` is the commit's store time, and the lease cleared on the actor row;
   - a failed attempt that will be retried: the same `commit` with `Rescheduled`: no outcome, the message back to
     pending with `failures` + 1, the lease cleared;
   - a lost claim (node died, lease ran out) or a release (node stop, a late claim answer): no commit; the claim and the
     release touch only the lease, and the next claim adds 1 to `lostClaims`;
   - a cancel of a pending message, a purge, a delete: `cancelled`/`purged` outcomes outside any turn, or the row goes;
   - a worker over HTTP: `POST /leases` is `claim_due`; `/leases/complete` is `complete_turn`, which calls the same
     store `commit` (so do its derived failures and the claim-limit admission); `/leases/release` is `release`.

   So every committed `Backend::commit` sets `last_turn_at` in the statement that releases the lease, whatever its
   outcome, local or remote. A claim, renewal, release, lost claim, fenced or rejected commit, cancel of a pending
   message, an operator's or another actor's pause, resume or purge never does (a turn that pauses, resumes or purges
   its own actor commits, so it does); a stop removes the row. The value is the commit's store time, equal to the
   `finishedAt` of the outcome it writes, so Factory's numbers stay. A later commit always overwrites it, also when a
   PostgreSQL clock stepped back. A claim-limit failure sets it though no handler ran: the rustdoc and the handoff say
   "the latest commit of a turn", not "the latest handler run". Not taken: the claim time (claims that never commit
   would count, and `/leases/complete` does not carry it); final outcomes only (a retried attempt is a turn that ran,
   by the domain language); leaving out claim-limit failures (a flag on `CommitRequest` for a rare case).

3. **Existing rows are null until their next turn.** Migration 10 only adds the nullable column. Null means: no turn of
   this life of the actor committed since the store reached schema 10 (a new actor, or one whose turns all came
   before). Delete and create starts null, as a new life. A restart in one commit (a supervisor's restart of a failed
   child) keeps the row on PostgreSQL and resets each column in place (`postgres/store.rs`, about line 2462): that
   statement sets `last_turn_at = NULL` too. Not taken: a backfill from the newest outcome (a scan with no
   index by actor on SQLite, inside the open; it counts outcomes of an earlier life and outcomes without a turn, misses
   reschedules and outcomes already gone: a time that looks exact and is not).

4. **Names and wire.** `last_turn_at: Option<Timestamp>` on `ActorRecord`, `ActorSnapshot` and `ActorView`; JSON
   `lastTurnAt`, the last field, after `pinnedTo`, with `#[schemars(with = "Option<Timestamp>")]` and
   `#[serde(default, with = "serde_instant::option")]`: always written, `null` for none, not required in the schema.
   Old clients ignore it (response bodies are lenient). A new client reads an older server's view without it as
   `None`, the same as "no turn yet"; the docs say so. Column `actors.last_turn_at`: `INTEGER` microseconds on SQLite,
   `timestamptz` on PostgreSQL, read with the other snapshot columns by `get` and `list_records`. Not taken:
   `last_turn_ended_at` (long; the rustdoc says it is the end); `#[non_exhaustive]` on the structs (breaks every
   literal now too, and is not asked).

5. **Change hints stay as they are** (ADR 0034). A commit that writes no state publishes nothing, so a view kept by
   hints can show an older `lastTurnAt`; a dashboard that shows it rereads the state page. Not taken: a hint for every
   commit (the change feed becomes a feed of turns, adds a `pg_notify` to commits that have none, and flips the case
   `changes_refused_rolled_back_and_fenced_commits_and_a_failed_turn_report_nothing`); a later change if Factory asks.

## Migration 10

Both SQL stores append `ALTER TABLE actors ADD COLUMN last_turn_at` (nullable, no default, no index: nothing queries
by it). It is additive: schema-9 nodes name the columns they read (since schema 6; spec "A store that is open keeps
working when a column is added"), so they keep running, insert actors without it and commit without setting it; a
schema-9 binary refuses the migrated store, so it cannot restart or roll back. Start new nodes first, then stop old
ones; until then, turns on old nodes leave the time as it was, and a schema-9 node's restart on PostgreSQL keeps
the old life's time (the ADR's Consequences and the migration-10 module docs say so). The memory store gets the
field. The module docs of
both `schema.rs` files name migration 10 as additive.

## Breakage

- Code: the `ActorView` literals in `cicada-app` tests (`src/output.rs` about line 385, `src/tui/ui.rs` about line 760)
  add `last_turn_at: None`, so the proposal's `Crates:` line gains `cicada-app`. Hosts' literals and exhaustive
  patterns of the three structs break too: **BREAKING**, 0.33.0, with an upgrade note.
- No doctest, link, guarantee row or skill route breaks: no doc block builds or destructures these structs.
- Generated: `docs/openapi.json` (`CICADA_UPDATE_OPENAPI=true`, the `ActorView` schema). Contracts, `fixtures/` and
  `docs/reference/cli.md` stay. `cicada describe actor` and `get actor -o json` show `lastTurnAt` without a code
  change; a table column or a TUI fact is not in this change.
- Handoff prose for the docs session: `docs/architecture.md` (schema version 10 and migration 10 under Store
  requirements; `lastTurnAt` in the actor-views paragraph of the HTTP contract; the hint gap under Change hints);
  "List actors with their state" in `guide/core.md` and `guide/http.md` (the field, null, older servers; dashboards use
  it instead of outcomes) and core's "Follow changes" (the gap); `guide/app.md` (`describe actor` and JSON show it);
  the upgrade guide for 0.33.0 (additive migration 10, literals) and its line in `operations.md`'s schema paragraph.

## Tests

- Conformance (memory, memory in real time, SQLite, PostgreSQL), a new module `last_turn.rs`, listed in
  `for_each_case!` and `every_case_is_generated`: (1) a new actor has none; a done commit sets it to its outcome's
  `finished_at`, in `get` and `list_records`; (2) a reschedule, a failure and a cancelled commit set it; a release, an
  expired and re-claimed lease, a rejected and a fenced commit, a cancel of a pending message, a purge and another
  actor's pause leave it; (3) delete and create starts at none. The restart in one commit is covered by adding the
  field to `control_a_restart_of_an_actor_that_is_there_starts_a_new_life_in_every_field`, and the fuzz comparison
  adds `last_turn_at` to `record()` in `crates/cicada/src/tests/fuzz/compare.rs`.
- Upgrade, SQLite and PostgreSQL: `a_database_of_schema_version_9_is_opened_and_its_actors_have_no_last_turn` (a
  schema-9 actor with a done outcome reads `None`; its next commit sets it). That old nodes keep running rests on the
  existing `added_column` test.
- Runtime on virtual time with `TestActors` (`tests/runtime/operations.rs`): `get_actor` and `list_actors_with_state`
  carry a local turn's time; a `complete_turn` sets it, a `release_turn` does not.
- API unit (`api/tests.rs`): `lastTurnAt` written as `null` and as an instant; an older view without it reads `None`.
- HTTP (`cicada-axum/tests/api.rs`): `GET /actors/{type}/{key}` and `GET /actors/states` write it, `null` before the
  first turn. Client (`cicada-client/tests/client.rs`): `get_actor` and `list_actors_with_state` return it. The
  OpenAPI drift test after regeneration. E2E classes: `ClusterApiTest`, `SampleExecutorTest`.

Size: four tasks (store, migration, conformance and upgrade tests; views and OpenAPI; HTTP and client tests; the
handoff) plus the finishing checks.

## To decide

Picks: A (1); every commit of the actor's turn, at its store time (2); null, no backfill (3); `lastTurnAt`, an ADR,
0.33.0 (4); no new change hints (5).

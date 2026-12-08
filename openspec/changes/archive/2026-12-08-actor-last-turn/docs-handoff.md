# Docs handoff for actor-last-turn

Version: 0.33.0, a new minor (**BREAKING**: three public structs gain a field). Refresh the dependency pins of
`docs/how-to/install.md` once it is published.

## What changed

- `ActorRecord`, `ActorSnapshot` and `ActorView` gain `last_turn_at: Option<Timestamp>` (ADR 0094). On the wire it is
  `lastTurnAt`, the last field of `ActorView` after `pinnedTo`: always written, `null` for none, an RFC 3339 instant in
  UTC otherwise; optional and nullable in the OpenAPI document of both routers.
- The value is the store time of the latest commit of a turn of the actor: the `finishedAt` of the outcome that commit
  wrote. Done, failed, cancelled (an operator's cancel of the running turn) and rescheduled (a retried attempt, which
  writes no outcome) commits count, and so does a claim-limit failure, which runs no handler; from a node or from a
  worker over HTTP through `POST /leases/complete`.
- A claim, a renewal, a release (`POST /leases/release`, a node stop), a lost claim, a fenced or rejected commit, a
  cancel of a pending message, an operator's purge, pause or resume, another actor's pause, resume or purge, and
  another actor's turn leave it. A turn that pauses, resumes or purges its own actor commits, so it counts.
- A new actor has none. A new life of an address has none: a delete and a create, and a restart in one commit (a
  supervisor's restart of a failed child). Existing actors have none until their next turn after the upgrade: no
  backfill from outcomes.
- Served by `ActorSystem::get_actor`, `ActorSystem::list_actors_with_state`, `GET /actors/{type}/{key}`,
  `GET /actors/states`, and `ActorClient::get_actor` / `list_actors_with_state`. `GET /actors` stays address-only.
  `cicada describe actor ADDR`, `cicada get actor ADDR -o json` and the TUI's describe screen (the whole actor view as
  JSON or YAML) show `lastTurnAt` without a code change; only the tables and the facts on the TUI's actor screen leave
  it out.
- Change hints are unchanged: a commit that writes no state publishes no hint, so a view kept up by hints can show an
  older `lastTurnAt` until it rereads the actor.
- Migration 10 of SQLite and PostgreSQL adds the nullable column `actors.last_turn_at` (no index). Additive.

Proof: the conformance module `crates/cicada/src/tests/conformance/last_turn.rs` (every backend: memory on a virtual
and a real clock, SQLite likewise, PostgreSQL), the field in
`control_a_restart_of_an_actor_that_is_there_starts_a_new_life_in_every_field`, the fuzz comparison
(`crates/cicada/src/tests/fuzz/compare.rs`), `a_database_of_schema_version_9_is_opened_and_its_actors_have_no_last_turn`
(SQLite and PostgreSQL upgrade tests), `get_actor_and_list_actors_with_state_carry_the_time_of_a_local_turn` and
`a_complete_turn_sets_the_last_turn_and_a_release_turn_does_not` (`crates/cicada/src/tests/runtime/operations.rs`),
`an_actor_view_writes_its_last_turn_and_reads_an_older_view_without_one` (`crates/cicada/src/api/tests.rs`),
`the_view_and_the_state_row_write_the_time_of_the_last_turn_null_before_the_first` and
`a_turn_completed_over_http_sets_the_last_turn_and_one_released_leaves_it` (`crates/cicada-axum/tests/api.rs`),
`both_routers_describe_the_last_turn_of_an_actor_view_as_optional_and_nullable` (`crates/cicada-axum/tests/openapi.rs`),
`get_actor_and_the_state_listing_return_the_time_of_the_last_turn` (`crates/cicada-client/tests/client.rs`).

## 1. Schema version 10 and migration 10

**Where.** `docs/architecture.md`, `Store requirements`, the paragraph on the SQL schema ("it is at version 9").

**Text.** The schema is at version 10. Migration 10 adds the nullable column `actors.last_turn_at` (ADR 0094,
`adr/0094-an-actor-keeps-the-time-of-its-last-turn.md`), with no backfill and no index; every existing actor has
none until its next committed turn. Every committed commit of the actor's own turn sets it to the commit's store time
in the statement that releases the lease; a restart in one commit (PostgreSQL resets the row in place) sets it to
null. It is additive: running schema-9 nodes keep working with the columns they name, but a schema-9 binary refuses
the migrated database, so it cannot restart or roll back.

**Caveats.** Until the old nodes stop, their turns leave the time as it was, and a schema-9 node's restart of an actor
in one commit on PostgreSQL keeps the old life's time.

## 2. `lastTurnAt` in the actor views

**Where.** `docs/architecture.md`, `HTTP contract`, the paragraph on actor views and `pinnedTo` ("Actor views always
write `pinnedTo`").

**Text.** Actor views (`GET /actors/{type}/{key}`, the rows of `GET /actors/states`) also always write `lastTurnAt`,
the last field: the store time of the latest commit of a turn of the actor (the `finishedAt` of the outcome it wrote),
`null` before the first and for a new life. A view without it (an older server) reads as none. `GET /actors` stays
address-only.

**Caveats.** A new client cannot tell an older server from an actor without a turn.

## 3. The change-hint gap

**Where.** `docs/architecture.md`, `Change hints`, the bullet **What publishes.**; and `docs/guide/core.md`,
`Follow changes`, the paragraph "Hints are best effort…".

**Text.** A turn that writes no state publishes no hint, though its commit moves the actor's `lastTurnAt` (ADR 0094):
a view kept up by hints can show an older `lastTurnAt`. A dashboard that shows it rereads the state listing now and
then, as for the other gaps.

**Caveats.** No hint was added on purpose (design decision 5); it may come later if a consumer asks.

## 4. The last turn in the state listing (core)

**Where.** `docs/guide/core.md`, `List actors with their state`.

**Text.** Each snapshot (`ActorSnapshot`, from `get_actor` and `list_actors_with_state`) has `last_turn_at`: when the
actor's latest turn ended, the store time of its commit, equal to the `finished_at` of its outcome. Done, failed,
cancelled and retried attempts count, and so does a claim-limit failure, which runs no handler; claims, releases, lost
claims, cancels of pending messages, purges, pauses from outside and other actors' turns do not. `None` before the
first turn, for a new life of the address, and for actors whose last turn came before the upgrade to 0.33.0. A
dashboard reads it from the listing instead of reading outcomes, which retention removes. Suggested example, not
compiled anywhere yet (as a doctest of `CoreGuideDoctests` it needs a `system` and an error type in hidden lines):

```rust
let page = system.list_actors_with_state("job/", None, 100).await?;
for actor in &page.items {
    println!("{} last turn: {:?}", actor.address, actor.last_turn_at);
}
```

**Caveats.** It is "the latest commit of a turn", not "the latest handler run": a claim-limit failure sets it. A turn
that never commits (a node that dies, a lease given back) does not.

## 5. The last turn over HTTP

**Where.** `docs/guide/http.md`, `List actors with their state`.

**Text.** Each row, like `GET /actors/{type}/{key}`, also includes `lastTurnAt` (`null` before the first turn), the
store time of the commit of the actor's latest turn, also of one a worker completed through `POST /leases/complete`.
Dashboards use it instead of reading outcomes per actor. A new client reads an older server's missing field as `None`,
the same as "no turn yet".

**Caveats.** As in 4; and a turn given back through `POST /leases/release` does not set it.

## 6. The command line shows it

**Where.** `docs/guide/app.md`, the paragraph after the pin example ("The wide table shows `PINNED-TO`…").

**Text.** From 0.33.0, `describe actor` and `-o json` also show `lastTurnAt`, the time of the actor's latest turn
(`null` before the first), and so does the TUI's describe screen, which shows the whole actor view as JSON or YAML.
Only the tables and the facts on the TUI's actor screen leave it out.

**Caveats.** None.

## 7. Upgrade to 0.33.0

**Where.** `docs/how-to/upgrading.md`, a new `Upgrade to 0.33.0` above `Upgrade to 0.32.1`; and its line in
`docs/operations.md`'s schema paragraph (after "Version 0.28.1's schema 9 …").

**Text.** Version 0.33.0 breaks Rust code that builds `ActorRecord`, `ActorSnapshot` or `ActorView` by all their fields
(add `last_turn_at: None`) or matches them by every field (add `..`). The store schema goes to version 10: migration
10 adds the nullable `actors.last_turn_at` and is additive. Start the new nodes first, then stop the old ones; do not
restart 0.32 nodes against the migrated schema (they refuse it). Existing actors show no last turn until their next
turn. The HTTP field is additive for readers in both directions. For `operations.md`: "Version 0.33.0's schema 10 only
adds `actors.last_turn_at` and is additive: start new nodes first, then stop old ones; turns on old nodes leave the
time as it was."

**Caveats.** Until the old nodes stop, their turns leave the time as it was, and a 0.32 node's restart of an actor in
one commit on PostgreSQL keeps the old life's time.

## Blocking

None. No doctest, link, guarantee row or skill route depends on these structs' fields.

## Status

Checks run on this branch, all passing: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets
--all-features -- -D warnings`; `cargo test --workspace` with `CICADA_PG_URL` (4335 passed, 0 failed);
`cargo test -p cicada-examples --doc` (77), `--test docs` (11) and `--test skill` (18); E2E `ClusterApiTest` (11) and
`SampleExecutorTest` (7); `openspec validate actor-last-turn --strict`. All prose above is proposed text; nothing is
written in the protected docs yet. `docs/openapi.json`, `CHANGELOG.md` and ADR 0094 are in the change.

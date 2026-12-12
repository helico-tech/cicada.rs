# Design

The runtime side of projections (ADR 0102): the `Projection` trait, the node that keeps its rows current through
`projection-store`'s five operations, the typed read, a status, and `TestActors` on virtual time. It lives in `cicada`,
as the store's operations are private to it (ADR 0018); `App::project` passes it on. Version: the batch's unreleased
version; nothing breaks.

## Decisions

1. **The trait**, in a new module `cicada::projection`, as the proposal writes it: `NAME`, `VERSION` (from 1),
   `FILTERS`, `type Row: Serialize + DeserializeOwned + JsonSchema + Send` (the schema is for `projection-api`),
   `fn sources(&self) -> &[&str]` (type names) and `fn rows(&self, actor: &SourceActor) -> impl Future<Output =
   Result<Rows<Self::Row>, HandlerError>> + Send`, as `Actor::handle` is declared, so the runner can spawn it.
   `SourceActor` holds what the store's check tracks: `address`, `state`, `version`, `created_at`, `parent` and `labels`
   (fixed for a life); not `paused` or `last_turn_at`, which change without a new version, so no scan would repair a
   row made from them (review B5; `projection-store` round 3, note 4). `Rows::row(key, ord, row)` collects them, a key
   unique within its actor. Each declared filter is a top-level field of the row's JSON: a string is its value, a
   missing field or `null` gives none, any other type is an error of that actor (decision 4).
   `ActorSystemBuilder::project(p)` and `App::project(p)` declare it. `initialize` (and so `start`) refuses with a
   `StartError` a name, a filter name or a filter count the store's bounds refuse (a name by the type-name rule, a
   filter name such as `endedAt` by `[a-zA-Z][a-zA-Z0-9_]*`: `projection-store` decision 7), `VERSION` 0, a source that is no
   valid type name, and a name declared twice; the core checks no source against the hosted types, as a node may
   host none of them (`serve --types none` with workers over HTTP). `App` refuses, before it opens the store, a
   source that no `App::host` names (review B2).

2. **One runner per projection and node**, a background task of `ActorSystem::start`, on a node with a store (a worker
   over HTTP runs none). It works on its own `VERSION` only:
   - at start and after every `Resync` hint, every 60 seconds, and when a retry fixed the last failing actor (code
     review 1, note 2), a **scan**: `projection_versions` first (its
     version complete or not, a higher one complete; never kept from an earlier scan, as an operator may remove the
     projection: `projection-remove`), then `projection_lag` page by page (100),
     and for each actor `get_actor`, `rows`, `replace_rows`. `Stale` and `Gone` are dropped: the next hint or scan
     sees the newer state. The store takes a result of an older snapshot of the actor's current life
     (`projection-store` decision 3, changed for round 2's B1), so a busy actor's rows lag by one call instead of
     never landing. A scan that went through all its pages with no actor failing calls `complete_projection` when its
     version is not complete yet: `Stale` then means a newer result of that life is written already, or the actor was
     deleted and created again, whose new life its hint writes (round 4, note 3), so steady commits do not hold a
     rebuild back (round 1, B3; round 2, B2). An actor created behind the scan's cursor is done
     by its hint;
   - between pages and while idle, the **hints**: `ActorSystem::changes("")`, filtered by the source types; a
     `Changed` actor is done as in the scan, a failing one too, as its state may be new (round 2, note 1). One rule,
     between pages and while idle: the runner takes the hints already received, each address once, does them, and
     only then takes the next batch, so a scan reaches its last page however fast hints come, and one busy actor's
     hints never queue before another's (the feed merges no repeats; round 3, B1; round 4, B2). A `Resync`, the first
     one at start included, marks one more scan after the current one and never restarts it;
   - one actor at a time (decision 3); each `rows` call runs in a task of its own with 60 seconds: past them, or
     when it panics, it is that actor's error (decision 4), as the executor catches a turn's panic (round 3, B2).

   `ActorSystem::stop` ends the runner and aborts the `rows` call under way (round 3, note 3).

   When `projection_versions` or an answer shows a complete version above its own (`Superseded`), the runner stops
   and logs it once: a newer node owns the projection now (ADR 0102). Its state says `stopped`.

3. **Pacing** (to decide 1). One actor at a time per projection and node, so a rebuild holds at most one store
   connection per projection, and hints are taken between pages, so a 5,000-actor rebuild does not hold up the
   changes made during it. No rate setting: the work is bounded by one write at a time, and the nodes that repeat it
   are the cost ADR 0102 accepts. Not taken: a configured rate (an option nobody asked for yet); parallel actors (more
   connections for a faster rebuild).

4. **Errors.** An error of `rows`, a result the store refuses as `StoreError::Invalid` (a bound, a key twice:
   `projection-store` round 3) or an actor it reads as `Corrupt`, or a time-out, is that actor's: it keeps its
   old rows and is tried again after 1 second, doubling to 5 minutes, in memory; a scan skips an actor whose time has
   not come. Each failure logs a warning with the projection, the actor and the error. An actor leaves the failing
   set when its rows are written, when it is gone (`Gone`, or a hint finds it deleted), or when a full scan no longer
   finds it behind (round 3, note 2). A store error that is not the actor's (a lost connection), in a scan or while a
   hint is handled, ends that work, and the runner runs a scan after the same back-off, as the hints missed meanwhile
   are not kept (round 3, B2; `projection-changes` sends `resync` after it). A version with a
   failing actor does not complete: completing would delete the older version's rows of that actor, so the older
   version is served until the error is fixed.

5. **The read**: `system.rows::<P>()` builds a query: `.filter(name, value)` for each declared filter (another name
   is `RowsError::Invalid`), `.descending()`, `.after(cursor)`, `.limit(n)` (1–1,000, default 100), and `.page().await`
   gives `RowsPage { version, complete, items: Vec<ProjectedRow<P::Row>>, next }`, each item `{source, key, ord, row}`.
   It reads the highest complete version, any node's; with none complete, `P::VERSION` as far as it is built, with
   `complete: false`, and an empty page while `projection_versions` does not list it yet (no first write; review
   B1). Its error is a new `RowsError` (`#[non_exhaustive]`; `OpError` is exhaustive and keeps its variants): a
   `Superseded` answer picks the version again, at most 3 times, then fails with `RowsError::Store` of the store's
   `Unavailable`. A cursor carries its version: one whose version is no longer the one read fails with
   `RowsError::VersionChanged`, so a screen knows to read from page one (`projection-api` round 2, B2). A filter
   given twice, a limit outside 1–1,000 and a cursor that does not decode are `RowsError::Invalid` (round 4, note 2). A row that
   does not decode as `P::Row` fails the page with `RowsError::Invalid` naming its version and key: an older version's row after a change
   of `Row`, until the new version completes, and during a rolling deploy a newer complete version's row on an older
   node (round 2, note 4). A `Row` that changes keeps old rows readable with `#[serde(default)]` (the rustdoc says so).
   Reading needs no declared projection.

   **`VERSION` only rises.** Code rolled back to a lower `VERSION` stops (decision 2) while the higher version's rows
   are served and no longer updated: roll back by raising `VERSION` again (Q1, decided in the loop; the rustdoc says
   so). The rustdoc says too that dropping a source type or changing `FILTERS` without raising `VERSION` leaves the
   old rows as they are, as scans read only the named types (round 4, note 1). And that `rows` reads only the actor
   and what every node with a store can reach: every such node runs it, `worker --store` included, and one that
   cannot reach a file fails that actor for good (Q1 of round 4, decided in the loop: documented, no setting). A
   node's `pool_warning` adds one connection per declared projection, and warns also on a node that hosts no
   type but declares projections (round 2, note 2).

6. **The status** (to decide 2): `system.projections()` gives one `ProjectionStatus` per declared projection: name,
   its version, `served_version` (the complete version reads serve, or none), `state` (`building`, `complete` or
   `stopped`; `projection-api` round 3, B1), `behind` (the actors found
   behind by the last scan), `failing` (the count, and up to 10 actors with their error and next try) and the store
   time of the last scan. `projection-api` shows it over HTTP and in `cicada get projections`.

7. **`TestActors`** (to decide 3): `run_until_idle`, and so `advance_time_by`, run each declared projection's scan once
   turns are idle, in the test's task, until a scan does nothing (writes no rows and completes nothing; an actor
   waiting out its back-off is skipped and is no work), then go on with any turns it caused; no runner task, no
   hints. A failing actor's back-off runs on virtual time, so `run_until_idle` returns while an actor fails and a
   later `advance_time_by` tries it again (round 3, note 1). Its count of turns does not count rows.
   Declared through `TestActorsBuilder::with(|node| node.project(p))`.

No E2E step: the sample service declares no projection; `serve` starts the runners, so the batch gate's class for it
is `ClusterApiTest`.

## Breakage

- Nothing breaks: new public API in `cicada` and `cicada-app`; no contract, wire format or guarantee changes.
- The builder updates the rustdoc that stops being true: `ActorSystem`'s "send-only" line and the "only serves HTTP"
  wording of `--types none` (its help text, so `docs/reference/cli.md` is regenerated), as such nodes run projections
  now (round 4, note 5).
- Handoff: projections in the core and app guides (the trait, the rules for filters and order, the read and its
  `complete`, raising `VERSION`, a `Row` that older rows must still decode, errors and the status, `TestActors`),
  their place in `docs/architecture.md`, the new `projection` module in the `AGENTS.md` map, `rows` reading only what
  every node can reach, and "what does the screen need" in the design guide.

## Design review

Round 1 (`app-projections.design.1`, not yet): B1 an empty page before the first write; B2 the core checks names only,
`App` checks the sources; B3 a scan completes when all it found was replaced; B4 an actor's refused or corrupt result
is its own error (duplicate keys are `Invalid` since `projection-store` round 3); B5 `SourceActor` without the fields
the store does not track. Notes taken: `rows` is `Send`, the pool warning, a cursor's version, the proposal's key
wording; the `ROWS` column was dropped in `projection-api`. Q1 decided in the loop: `VERSION` only rises, documented.
Round 2 (`app-projections.design.2`, not yet): B1 a busy actor's rows: `projection-store` reopened, its store takes a
result of an older snapshot of the current life; B2 one completion rule in the design and the spec; B3 scenarios for
the error paths. Notes taken: a hint retries a failing actor, `VERSION` 0 and bad source names refused, the pool
warning without hosted types, a newer version's rows on an older node, the E2E class. Q1 decided in the loop:
`projection-store` is reopened before it lands. Round 3 (`app-projections.design.3`, not yet): B1 between pages only
the hints already received, each address once, and a `Resync` adds one scan; B2 a panic in `rows` is the actor's
error, a store error during a hint ends in a scan. Notes taken: `TestActors` idle when a scan does nothing, when an
actor leaves the failing set, `stop` aborts `rows`, camelCase filter names and type-name projection names in
`projection-store` (sent to its builder), `served_version` and the state `complete` as `projection-api` shows them.
Note 5 (size): checked when the tasks are written. Round 4
(`app-projections.design.4`, not yet): B1 the spec's start refusal and `TestActors` wording as the design says; B2
one rule for hints, idle too, with a scenario. Notes taken: a dropped type or changed filters without a raise, the
scenarios of a gone actor, a corrupt one and `stop`, `RowsError::Invalid` for bad queries, the `Stale` sentence, the
rustdoc and handoff. Q1 decided in the loop: `rows` reads only what every node with a store can reach, documented.
The fixes were the design's own rules restated, so no round 5.

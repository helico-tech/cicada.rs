# Design

The runtime side of projections (ADR 0102): the `Projection` trait, the node that keeps its rows current through
`projection-store`'s five operations, the typed read, a status, and `TestActors` on virtual time. It lives in `cicada`,
as the store's operations are private to it (ADR 0018); `App::project` passes it on. Version: the batch's unreleased
version; nothing breaks.

## Decisions

1. **The trait**, in a new module `cicada::projection`, as the proposal writes it: `NAME`, `VERSION` (from 1),
   `FILTERS`, `type Row: Serialize + DeserializeOwned + Send`, `fn sources(&self) -> &[&str]` (type names) and
   `async fn rows(&self, actor: &ActorSnapshot) -> Result<Rows<Self::Row>, HandlerError>`. `Rows::row(key, ord, row)`
   collects them. Each declared filter is a top-level field of the row's JSON: a string is its value, a missing field
   or `null` gives none, any other type is an error of that actor (decision 4). `ActorSystemBuilder::project(p)` and
   `App::project(p)` declare it; `build` refuses with a `StartError` a name, a filter name or a filter count the store's
   bounds refuse, a name declared twice, and a source type this node neither hosts nor registers.

2. **One runner per projection and node**, a background task of `ActorSystem::start`, on a node with a store (a worker
   over HTTP runs none). It works on its own `VERSION` only:
   - at start and after every `Resync` hint, and every 60 seconds, a **scan**: `projection_lag` page by page (100),
     and for each actor `get_actor`, `rows`, `replace_rows`. `Stale` and `Gone` are dropped: the next hint or scan
     sees the newer state. A scan that finds nothing behind, with no actor failing, calls `complete_projection` when
     its version is not complete yet;
   - between pages and while idle, the **hints**: `ActorSystem::changes("")`, filtered by the source types; a
     `Changed` actor is done at once, as in the scan;
   - one actor at a time (decision 3); each `rows` call has 60 seconds, past them it is an error.

   When `projection_versions` or an answer shows a complete version above its own (`Superseded`), the runner stops
   and logs it once: a newer node owns the projection now (ADR 0102). Its state says `stopped`.

3. **Pacing** (to decide 1). One actor at a time per projection and node, so a rebuild holds at most one store
   connection per projection, and hints are taken between pages, so a 5,000-actor rebuild does not hold up the
   changes made during it. No rate setting: the work is bounded by one write at a time, and the nodes that repeat it
   are the cost ADR 0102 accepts. Not taken: a configured rate (an option nobody asked for yet); parallel actors (more
   connections for a faster rebuild).

4. **Errors.** An error of `rows`, a bound the store refuses (`StoreError::Invalid`) or a time-out keeps the actor's
   old rows and is tried again after 1 second, doubling to 5 minutes, in memory; a scan skips an actor whose time has
   not come. Each failure logs a warning with the projection, the actor and the error. A store error that is not the
   actor's (a lost connection) ends the scan, and the runner starts again after the same back-off. A version with a
   failing actor does not complete: completing would delete the older version's rows of that actor, so the older
   version is served until the error is fixed.

5. **The read**: `system.rows::<P>()` builds a query: `.filter(name, value)` for each declared filter (another name
   is `OpError::Invalid`), `.descending()`, `.after(cursor)`, `.limit(n)` (1–1,000, default 100), and `.page().await`
   gives `RowsPage { version, complete, items: Vec<ProjectedRow<P::Row>>, next }`, each item `{source, key, ord, row}`.
   It reads the highest complete version, any node's; with none complete, `P::VERSION` as far as it is built, with
   `complete: false`. A `Superseded` answer picks the version again, at most 3 times. A row that does not decode as
   `P::Row` fails the page with `OpError::Invalid` naming its version and key: a row changed so that the older version
   cannot be read needs `#[serde(default)]` or fails reads until the new version completes (the rustdoc says so).
   Reading needs no declared projection.

6. **The status** (to decide 2): `system.projections()` gives one `ProjectionStatus` per declared projection: name,
   its version, `state` (`building`, `current` or `stopped` with the complete version), `behind` (the actors found
   behind by the last scan), `failing` (the count, and up to 10 actors with their error and next try) and the store
   time of the last scan. `projection-api` shows it over HTTP and in `cicada get projections`.

7. **`TestActors`** (to decide 3): `run_until_idle`, and so `advance_time_by`, run each declared projection's scan once
   turns are idle, in the test's task, until a scan finds nothing to do, then go on with any turns it caused; no
   runner task, no hints. A failing actor's back-off runs on virtual time. Its count of turns does not count rows.
   Declared through `TestActorsBuilder::with(|node| node.project(p))`.

## Breakage

- Nothing breaks: new public API in `cicada` and `cicada-app`; no contract, wire format or guarantee changes.
- Handoff: projections in the core and app guides (the trait, the rules for filters and order, the read and its
  `complete`, raising `VERSION`, a `Row` that older rows must still decode, errors and the status, `TestActors`),
  their place in `docs/architecture.md`, and "what does the screen need" in the design guide.

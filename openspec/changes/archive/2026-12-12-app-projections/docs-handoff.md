# Docs handoff for app-projections

Version: 0.36.3. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

Projections (ADR 0102) are public now, on top of `projection-store`'s tables. All additive; no contract, wire format,
guarantee or HTTP route changes (the HTTP side is `projection-api`).

- `cicada::projection` (new module): the trait `Projection` (`NAME`, `VERSION` from 1, `FILTERS`, `type Row`,
  `sources()`, `async fn rows(&self, &SourceActor) -> Result<Rows<Row>, HandlerError>`), `SourceActor` (address,
  state, version, created_at, parent, labels), `Rows` (`new`, `row(key, ord, row)`), `RowsQuery`, `RowsPage`,
  `ProjectedRow`, `RowsError` (`Invalid`, `VersionChanged { cursor, current }`, `Store`), `ProjectionStatus`,
  `ProjectionState` (`Building`, `Complete`, `Stopped`) and `FailingActor`.
- `ActorSystemBuilder::project(p)` and `cicada_app::App::project(p)` declare one; `ActorSystem::rows::<P>()` reads;
  `ActorSystem::projections()` gives the status.
- A started node runs one runner per declared projection, also when it hosts none of the source types (`serve --types
  none`, a node built without `host`): scans at start, after every `Resync`, every 60 s and when a retry fixed the
  last failing actor (so a version completes within seconds of that fix); the change hints in
  between, each address once; one actor at a time; `rows` in a task of its own for at most 60 s. A worker over HTTP
  runs none.
- `TestActors::run_until_idle` (and so `advance_time_by`) runs a scan of each declared projection once the turns are
  idle, until a scan does nothing. Declared with `TestActorsBuilder::with(|node| node.project(p))`.
- Proof: `crates/cicada/src/tests/runtime/projections.rs` (every runner scenario of the spec, on virtual time),
  `crates/cicada/src/tests/projection_reads.rs` (the read scenarios on memory, SQLite and PostgreSQL),
  `crates/cicada/tests/projections.rs` (`TestActors`), `crates/cicada-app/tests/projections.rs` (`App::project` and
  its refusal). The rustdoc of `cicada::projection` has the example below as a doctest.
- Rustdoc changed: `ActorSystem` no longer says a node without types is send-only ("runs no turns"); the error of
  `worker --types none` says `none` is for "a node that runs no turns". `docs/reference/cli.md` does not change (the
  help text of `--types` was already true).

## 1. Projections in the core guide

**Where.** `docs/guide/core.md`, a new section `Projections: lists for a screen`, after the section on the change
feed (`ActorSystem::changes`).
**Text.** Why: a screen needs lists that no single actor holds in the right shape (one actor that becomes many rows,
lists over several types, rows that need a file); reading every actor's state per request is slow (about 0.5 s at
5,000 actors). A projection is a function from one actor of its source types to any number of rows; Cicada runs it
outside the turn soon after a commit and replaces that actor's rows in one transaction.

```rust
struct CodeFindings;

impl Projection for CodeFindings {
    const NAME: &'static str = "code-findings";
    const VERSION: u32 = 1; // raise it and the rows are built again
    const FILTERS: &'static [&'static str] = &["repo", "state"];
    type Row = FindingRow;

    fn sources(&self) -> &[&str] {
        &["sigrid.repo"]
    }

    async fn rows(&self, repo: &SourceActor) -> Result<Rows<FindingRow>, HandlerError> {
        let state: RepoState = serde_json::from_value(repo.state.clone())?;
        Ok(state.findings.iter().fold(Rows::new(), |rows, f| {
            let row = FindingRow { repo: state.name.clone(), state: f.state.clone(), title: f.title.clone() };
            rows.row(&f.id, f.severity, row)
        }))
    }
}

let system = ActorSystem::builder(store).host(SigridRepoActor).project(CodeFindings).build();
let page = system.rows::<CodeFindings>().filter("repo", "monorepo").limit(50).page().await?;
```

(Compiled from the module rustdoc of `crates/cicada/src/projection/mod.rs` and the `RowsQuery` rustdoc in
`crates/cicada/src/projection/read.rs`; as a guide doctest it needs the `FindingRow`, `RepoState` and actor stubs.)

Then the rules, in this order:
- **Rows.** A key is unique within its actor (1–256 bytes; a key twice is that actor's error). The order is one `i64`;
  a read sorts by `(ord, source, key)`, or the reverse with `.descending()`. Bounds: at most 10,000 rows and 16 MiB per
  actor, 64 KiB per row.
- **Filters.** Each name in `FILTERS` (at most 8, `[a-zA-Z][a-zA-Z0-9_]*`) is a top-level field of the row's JSON:
  a string is its value, a missing field or `null` gives none, any other type is an error of that actor. A read
  filters by equality only; a name not declared, or given twice, is `RowsError::Invalid`.
- **When rows change.** Soon after the commit, not in it: a read right after a send may still see the old rows. A
  scan at start, after every `Resync`, every 60 s and after the fix of the last failing actor finds every actor whose
  rows were not made from its current
  snapshot, so a restart, a missed hint and a new version are the same case. A busy actor's rows may lag by one call.
  An actor's delete removes its rows in its transaction.
- **The read.** `system.rows::<P>()` with `.filter`, `.descending()`, `.after(cursor)`, `.limit(n)` (1–1,000, default
  100), then `.page()`: `RowsPage { version, complete, items: [ProjectedRow { source, key, ord, row }], next }`. It
  reads the highest complete version, any node's; while none is complete, `P::VERSION` as far as it is built
  (`complete: false`), and an empty page before the first write. It needs no declared projection, so any node can
  read.
- **Raising `VERSION`.** The new version is built beside the old one, which reads serve until a scan of the new one
  went through every actor with none failing; completing it removes the old rows. A cursor of the old version then
  fails with `RowsError::VersionChanged`: read again from the first page. `VERSION` only rises: a node whose version
  is below a complete one stops and writes nothing, so roll back by raising `VERSION` again, not by lowering it.
  Dropping a source type or changing `FILTERS` without raising `VERSION` leaves the rows already written as they are.
- **A `Row` that changes.** A read decodes every row of the version it serves as `P::Row`, also rows older code wrote
  (until the new version completes) and, during a rolling deploy, a newer complete version's rows on an older node. Give
  added fields `#[serde(default)]`; a row that does not decode fails the page with `RowsError::Invalid`.
- **What `rows` may read.** Every node with a store that declares the projection runs it (`serve`, `worker --store`,
  a node without hosted types); there is no lease, and the store refuses an older result. So `rows` reads only the
  actor and what every such node can reach: a node that cannot reach a file fails that actor for good.
- **Errors.** An error, a panic or a time-out (60 s) of `rows`, rows the store refuses, or an actor the store reads as
  corrupt keep that actor's old rows; it is tried again after 1 s, doubling to 5 min, and a warning is logged each
  time. A failing actor keeps its version from completing, so the older version stays served. A store error (a lost
  connection) ends the work under way; a scan follows after the same back-off.
- **The status.** `system.projections()`: per declared projection its `version`, `served_version`, `state`
  (`Building`, `Complete`, `Stopped`), `behind` (actors the last scan found behind), `failing` and up to 10
  `failing_actors` with their error and `next_try`, and `last_scan_at`.
- **Connections.** A node needs one PostgreSQL connection more per declared projection; the pool warning at start
  counts them, also on a node that hosts no type.
**Caveats.** Not provided: rows made from several actors together, sums and counts (read the rows and add them up),
rows that outlive their actor, rows in the same commit as the actor, reading one's own write, any order across actors.
The HTTP routes, the browser's change feed and `cicada get projections` come with `projection-api` and
`projection-changes`; do not document them yet.

## 2. Projections under `TestActors`

**Where.** `docs/guide/core.md`, the testing section (`TestActors`), a paragraph after `run_until_idle`.
**Text.** Declare a projection with `TestActors::builder().with(|node| node.host(CounterActor).project(Totals))`.
`run_until_idle` (and so `advance_time_by`) runs a scan of each declared projection once the turns are idle, in the
test's task and without hints, until a scan writes no rows and completes nothing; its count of turns does not count
rows. Then `test.system().rows::<Totals>().page().await` holds the state the turns left. An actor whose `rows` fails
waits out its back-off on virtual time: `run_until_idle` returns with it failing (see `projections()`), and
`advance_time_by(Duration::from_secs(1))` after the fix writes its rows. Example: `crates/cicada/tests/projections.rs`,
`a_failing_actor_waits_out_its_back_off_on_virtual_time`.
**Caveats.** None.

## 3. `App::project` in the app guide

**Where.** `docs/guide/app.md`, after the section on `App::host` (or where `--types` is described).
**Text.** `App::new().host(SigridRepoActor).project(CodeFindings)`: the node of `serve` and of `worker` on the store
runs the projection, also under `--types none` or a `--types` that leaves the source types to other nodes; a worker
over HTTP has no store and runs none. Every source a projection names must be a type of some `App::host`, or `serve`
and `worker` refuse to start with exit code 2, before they open the store (`projection code-findings: its source x is
a type that no App::host names`). Each node of the app repeats the work of each projection; that is the price of
having no lease (ADR 0102). Example: `crates/cicada-app/tests/projections.rs`.
**Caveats.** The `--types` help says `serve also takes none`; such a node runs no turns but still runs the
projections.

## 4. Projections in the architecture

**Where.** `docs/architecture.md`, after the change feed (ADR 0034) part, and the migrations paragraph (projection-store's
item 2 already says "The architecture's description of projections themselves waits for `app-projections`").
**Text.** A projection (ADR 0102) is a named, versioned function from one actor of its source types to rows; it never
takes part in a turn. Each node with a store that declares it runs one runner per projection: scans
(`projection_lag` pages of 100, then `get`, `rows`, `replace_rows` per actor) at start, after every `Resync`, every
60 s and when a retry fixed the last failing actor, the change hints between pages and while idle, one actor at a time. The store writes only a result of the
actor's current life not older than the last written, and none below a complete version, so any node may write and
there is no lease. A scan that went through all its pages with no actor failing completes the version, which removes
the older ones; a node whose version is below a complete one stops. Reads pick the highest complete version.
**Caveats.** The HTTP side comes with `projection-api`.

## 5. The `AGENTS.md` map

**Where.** `AGENTS.md`, the `crates/cicada` row of the map.
**Text.** Add after `observer` (`TurnObserver`): "`projection` (`Projection`, `Rows`, `SourceActor`, the read
`RowsQuery` in `read.rs`, the runner and `Work` in `runner.rs`; ADR 0102)". And in `tests`: the runtime tests of
projections are in `src/tests/runtime/projections.rs`, the reads on every store in `src/tests/projection_reads.rs`.
**Caveats.** None.

## 6. "What does the screen need" in the design guide

**Where.** `docs/guide/design.md`, a new step or subsection where the guide asks what reads the system serves (near
ownership and the change feed).
**Text.** Ask what each screen lists, filters and sorts. A list that one actor holds in the right shape is read from
that actor. A list over many actors, or one actor that becomes many rows, is a projection: the app shapes the rows
(the actor does not know which screens exist), Cicada keeps them current soon after each commit, and the screen pages
through them by filters and one order. Keep in the actor what decides; put in a projection what only shows. Sums and
counts over many actors are added up by the app from the rows. A row that needs data outside the actor reads only what
every node with a store can reach.
**Caveats.** Rows lag the commit a little; a screen that must show its own write at once reads the actor.

## 7. Correction to `projection-store`'s handoff

**Where.** `docs/how-to/upgrading.md`, `Upgrade to 0.36.3`, and `docs/operations.md`, `Upgrading` (projection-store
items 3 and 4).
**Text.** 0.36.3 itself adds projections (`app-projections` is in the same batch): drop the caveat "Nothing declares a
projection in 0.36.3 itself" and the words "(a later release adds them)". The rule stays: every node runs 0.36.3
before any node declares a projection.
**Caveats.** None.

## Blocking

None.

## Status

Checks run: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `CICADA_PG_URL=… cargo test --workspace` (4,864 passed, 0 failed, docs, skill and CLI reference tests included), `cargo check` of `cicada` and `cicada-app` with each feature alone, `openspec validate app-projections --strict`. All text above is proposed; nothing protected was edited. The Rust block of item 1
compiles as the module doctest of `crates/cicada/src/projection/mod.rs` (with its stubs) and the `RowsQuery` doctest.

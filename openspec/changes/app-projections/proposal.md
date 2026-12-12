# Proposal

## Why

An app with a screen needs lists that no single actor holds in the right shape. Factory's pages show it: the code
findings are one repository actor that becomes many rows, the work list joins several flow types, the overview adds up
many runs, and a run's row needs counts from a file. Today each request reads the full state of every run, about 11 kB
each with its journal: about 0.15 s at 1,000 runs and 0.5 s at 5,000 (SQLite, debug build). Factory first kept such
lists in memory from the change feed and removed that after a review: about 1,300 lines with tests, because the change
hints are best effort and the browser could hear of a change before the list had it.

A view declared by the actor was weighed first and dropped: it gives one row per actor, and an actor should not know
which screens exist. The owner chose on 2026-12-12 that the app shapes the rows and Cicada stores them (P2), just after
the commit (T2), and that the rows of a removed actor go with it (H1).

## What Changes

- An app writes one function per list, from one actor to any number of rows:

  ```rust
  struct CodeFindings;

  impl Projection for CodeFindings {
      const NAME: &'static str = "code-findings";
      const VERSION: u32 = 1; // raise it and Cicada rebuilds the rows
      const FILTERS: &'static [&'static str] = &["repo", "state"];
      type Row = FindingRow;

      fn sources(&self) -> &[&str] {
          &["sigrid.repo"]
      }

      async fn rows(&self, repo: &ActorSnapshot) -> Result<Rows<FindingRow>, HandlerError> {
          let state: RepoState = serde_json::from_value(repo.state.clone())?;
          // .row(key, order, row): the key is unique within the projection, the order sorts the list
          Ok(state.findings.iter().fold(Rows::new(), |rows, f| rows.row(&f.id, f.severity, FindingRow::of(f))))
      }
  }

  App::new().host(SigridRepoActor).project(CodeFindings)
  ```

- Cicada calls it soon after a commit changed an actor of a source type, and replaces that actor's rows in one
  transaction. It runs outside the turn, so it may read a file, and a slow or failing one never holds up an actor.
- **Nothing is missed, without a log of events.** Cicada keeps, per projection and source actor, the creation time and
  the version it last handled, and compares them with the actors' own. An actor that differs is done again, one that is
  gone loses its rows. A change hint only makes this faster. A restart, a missed hint and a new projection are the same
  case.
- **Raising `VERSION` rebuilds.** The old rows are served until the new ones are complete.
- An error for one actor keeps its old rows, is tried again with a back-off and does not stop the others.
- The app reads the rows in code: `system.rows::<CodeFindings>().filter("repo", "monorepo").limit(50)`, paged.
- The tables and the store's operations come from `projection-store`, with ADR 0102.

## Decided

In the change loop on 2026-12-12, under the owner's standing yes, with the split into `projection-store` and this
change (ADR 0102): every node with a store that declares a projection runs it, and the store refuses an older result,
so there is no lease; a node whose version is lower than a complete one stops; filters are equality on declared string
fields; one `i64` order per projection; a key unique per source actor; the bounds are in `projection-store`'s design.

The three open points were decided in the loop on 2026-12-12, under the owner's standing yes (`design.md`, decisions
3, 6 and 7): one actor at a time per projection and node; a status per projection; `TestActors` runs the scans in
`run_until_idle`.

## Out of scope

- HTTP, the browser and the command line: `projection-api`.
- Rows that outlive their actor, so history over more time than the actors are kept (H2).
- Rows made from several actors together, and sums and counts: the app reads the rows and adds them up.
- Rows in the same commit as the actor, and reading one's own write at once.
- Running projections in a worker over HTTP: it has no store. The nodes with a store do the work for its actors too.

## Order

After `projection-store`. Before `projection-api`.

## Impact

Crates: cicada, cicada-app, cicada-test.

Additive public API on `projection-store`'s tables. No guarantee, contract or turn changes. The
architecture, core and app guides, and a place in the design guide for "what does the screen need", through the handoff.

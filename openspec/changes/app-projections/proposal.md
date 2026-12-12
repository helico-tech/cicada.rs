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
- An appended migration adds the tables. A new ADR: what a projection promises and what it does not.

## To decide

- Which node runs a projection when several have it. My proposal: one at a time, by a lease in the store, so that a
  second node takes over. The other way: each node does it and a write with an older version is refused.
- During a rolling upgrade two nodes have different versions of one projection: the lower one stops (my proposal).
- How a row is filtered: equality on the declared top-level fields of its JSON, and how both stores index that.
- One order per projection (my proposal); a second order is a second projection, or the app sorts.
- A row's bounds, and the number of rows of one actor (a CVE memory holds up to 5,000 findings).
- How a full rebuild is kept from using all the store's time.
- What a node shows of a projection that is behind or failing.

## Out of scope

- HTTP, the browser and the command line: `projection-api`.
- Rows that outlive their actor, so history over more time than the actors are kept (H2).
- Rows made from several actors together, and sums and counts: the app reads the rows and adds them up.
- Rows in the same commit as the actor, and reading one's own write at once.
- Running projections in a worker over HTTP: it has no store. The nodes with a store do the work for its actors too.

## Order

After `sandbox-changes`. Before `projection-api`.

## Impact

Crates: cicada, cicada-app, cicada-test.

A schema change (an appended migration) and additive public API. No guarantee, contract or turn changes. The
architecture, core and app guides, and a place in the design guide for "what does the screen need", through the handoff.

# Design

The two actor listings take labels next to the prefix: an actor is listed when its address starts with the prefix and
it has every label given, with that value. It builds on `actor-labels` ([ADR 0098](../../../docs/adr/0098-names-labels-and-parents.md),
whose Consequences name this change), which lands first. An additive query parameter, a response header and an index:
no stored data or worker wire changes, and no guarantee, so no new ADR; the HTTP contract of `docs/architecture.md`
gets the parameter and the header through the handoff. **BREAKING** for a few Rust calls (Breakage).

## Decisions

1. **The query form: `label=name=value`, repeated.** `GET /actors?prefix=runs.run/&label=repo=monorepo&label=kind=run`.
   Each is split at its first `=`, so a value may hold `=`. Name and value follow the bounds of ADR 0098; a missing
   `=`, a bad name or value, the same name twice or more than 16 labels is 400, as a bad `limit` is. No `label`
   parameter lists as today. In Rust, `.label` on a name given before replaces its value, as a map does. Not taken: one `labels=a=b,c=d` (a value with a comma needs an escape); Kubernetes'
   selector grammar (more than equality, out of scope).

2. **The Rust shape: `ActorFilter`, which a prefix converts into.** A new `cicada::ActorFilter` (at the crate root,
   not in the prelude, which is for defining actors), with
   `ActorFilter::prefix("runs.")`, `ActorFilter::new()` for all, `.label(name, value)`, public fields `prefix` and
   `labels: BTreeMap<String, String>`, `#[non_exhaustive]`, and `From<&str>`, `From<&String>` and `From<String>`.
   `ActorSystem::list_actors` and `list_actors_with_state` take `filter: impl Into<ActorFilter>` where they took
   `prefix: &str`, and check it (`OpError::Invalid`); the client's `list_actors` and `list_actors_with_state` take it
   the same way and send it as it is, so the server's 400 refuses a bad one (a `ClientError`); the check stays
   crate-private. So `list_actors("runs.", None, 100)` still compiles:

   ```rust
   let filter = ActorFilter::prefix("runs.").label("repo", "monorepo").label("finding", "fafe3eb5");
   let page = system.list_actors_with_state(filter, None, 100).await?;
   ```

   The private store trait's `list` and `list_records` take `&ActorFilter`. Not taken: a `labels` parameter on each
   method (breaks every call); new methods `list_actors_labelled` (four more methods for one filter).

3. **Storage: a GIN index on PostgreSQL, a scan on SQLite.** Migration 12 on PostgreSQL:
   `CREATE INDEX actors_labels ON actors USING gin (labels jsonb_path_ops)`, and the listing adds
   `AND labels @> $n::jsonb` with the filter's labels as one object, only when labels are given. SQLite has no index
   and adds one `json_extract(labels, ?) = ?` per label, the path `$."<name>"` bound as a parameter, never formatted
   into the SQL; it scans the prefix range, and the whole table on every page when there is no prefix. SQLite is a
   one-node store, and its migration 12 is an empty step that keeps both stores' version numbers equal (decision 5).
   The memory store compares maps. The order, the cursor (the last address of a page) and the limit stay as they
   are; a page may hold fewer items than `limit` only on the last page, as now. Not taken: an expression index per
   name on SQLite (the names are the host's); a label table (ADR 0098 chose the column).

4. **Where the filter is.** `GET /actors`, `GET /actors/states`, `ActorSystem::list_actors` and
   `list_actors_with_state`, the client's two, and `cicada get actors --label name=value` (repeated; a bad one is a
   usage error, exit 2). Not here: `GET /actors/{type}/{key}/children` (a parent's children are few, and they inherit
   its labels anyway), `stats`, the change feed, messages, outcomes and the TUI.

5. **An older server ignores `label`, so the client checks (review B1).** An older `Params::of` reads only the names it
   knows: `GET /actors?label=…` to a 0.33 server, or to an old node behind a load balancer during a rolling deploy,
   answers 200 with every actor under the prefix, and a host that acts on that list (deletes it) acts on all of them.
   So a server of this version that applied a label filter writes the response header `Cicada-Label-Filter: applied`
   on both listings, and the client, when it sent labels, fails with a `ClientError` ("the server ignored the label
   filter; upgrade it") on an answer without it; `cicada get actors --label` exits 1 then. The upgrade and HTTP guides
   say: upgrade every server before a client filters. Not taken: a note alone (a silent wrong list); checking the views
   of `GET /actors/states` (not possible for the address listing); a new route (a second listing for one filter).

6. **Migration 12 is additive, on both stores.** A node of version 11 that keeps running never uses the index and
   cannot open the migrated database. On PostgreSQL `CREATE INDEX` runs inside the migration's transaction, not
   `CONCURRENTLY`, so it holds writes to `actors` while it builds (one pass over the table); the module docs say so.
   SQLite's migration 12 is an empty step with a comment, so that a schema version means the same migrations on both
   stores, as it does today (both at 10, 11 after `actor-labels`). Not taken: SQLite staying at 11 (the docs and the
   upgrade guide would name two numbers for one release).

## Breakage

- Code: calls of `list_actors` and `list_actors_with_state` (system and client) with `&str`, `&String` or `String`
  keep compiling. A call with another type that derefs to `str` (`&Arc<str>`, `&Box<str>`) or with `p.as_ref()` in
  generic code (E0283: the target cannot be inferred) adds `.as_str()` or `&*`: a line on the 0.34.0 **BREAKING**
  list. The store trait is private.
- No doctest, link, guarantee row or skill route breaks; the builder confirms with the `cicada-examples` doc, docs and
  skill tests.
- Generated: `docs/openapi.json` (the `label` parameter on both listings), `docs/reference/cli.md` (`get actors`).
- Handoff: the core guide (list by labels, `ActorFilter`; on SQLite a filter without a prefix scans the whole table on
  every page), the HTTP guide (`label=`, the header, upgrade servers first), the app guide
  (`get actors --label`), the operations guide (migration 12 holds writes while it builds the index on PostgreSQL),
  the upgrade guide (0.34.0: migration 12; upgrade servers before clients filter), `docs/architecture.md` (the
  listings take labels; the header).

## Design review

Round 1 (`actor-label-filter.design.1`, not yet): B1, an older server ignores `label`, became decision 5. Taken from
the notes: the calls that stop compiling are on the BREAKING list, the client sends the filter unchecked and the server
refuses it, `.label` replaces a name, the SQLite path is bound and the PostgreSQL clause is added only with labels,
`ActorFilter` stays out of the prelude, and the SQLite scan is in the handoff. The reviewer's Q1 (a note or a client
check) was decided in the loop: the header check.

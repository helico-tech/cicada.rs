# Docs handoff for actor-label-filter

Version: 0.34.0, the batch `actor-labels` opened (**BREAKING**: the listings take `impl Into<ActorFilter>` where they
took `&str`). Refresh the dependency pins of `docs/how-to/install.md` once it is published. This builds on the handoff
of `actor-labels` (`openspec/changes/archive/2026-12-12-actor-labels/docs-handoff.md`); where both name a schema
version, this one wins: the stores now write schema version 12.

## What changed

- The two actor listings filter by labels next to the prefix: an actor is listed when its address starts with the
  prefix and it has every given label with that value, across types. Order, cursors (the last address of a page) and
  limit stay as without labels; no labels lists as before.
- Rust: `cicada::ActorFilter` (crate root, not the prelude), `#[non_exhaustive]`, with `ActorFilter::new()` (all),
  `ActorFilter::prefix("runs.")`, `.label(name, value)` (a name given again replaces its value) and the public fields
  `prefix: String` and `labels: BTreeMap<String, String>`; `From<&str>`, `From<&String>`, `From<String>`.
  `ActorSystem::list_actors` and `list_actors_with_state`, and `ActorClient::list_actors` and
  `list_actors_with_state`, take `filter: impl Into<ActorFilter>`. The system refuses a label beyond the bounds of a
  label, or more than 16, with `OpError::Invalid`; the client sends the filter as it is and the server's `400` comes
  back as a `ClientError::Api`.
- HTTP: `GET /actors` and `GET /actors/states` take `label=name=value`, repeated, split at the first `=` (so
  `label=expr=a%3Db` and `label=expr=a=b` both mean `expr` = `a=b`). One without `=`, a bad name or value, a name
  twice or more than 16 is `400` `urn:cicada:problem:bad-request`. With a `label` the `200` has the header
  `Cicada-Label-Filter: applied` (`cicada::api::LABEL_FILTER_HEADER`, `LABEL_FILTER_APPLIED`); without one it has no
  such header. `docs/openapi.json` names the parameter (array, form style) and the header on both listings.
- Client: with labels, a `200` without `Cicada-Label-Filter: applied` is a `ClientError::Body` whose message says "the
  server ignored the label filter". A server before 0.34.0 ignores `label` and would list every actor under the
  prefix; the check keeps that from looking like a filtered list. Without labels the client does not look for it.
- Command line: `cicada get actors --label name=value`, repeated, with `--prefix`, `--limit` and `--all`. A bad label
  or a name given twice is a usage error (exit 2); a server that ignored the filter makes the command fail (exit 1).
  `cicada create actor --label` now also refuses a name given twice (exit 2). `docs/reference/cli.md` is regenerated.
- Storage: migration 12. PostgreSQL: `CREATE INDEX actors_labels ON actors USING gin (labels jsonb_path_ops)`, and a
  filtered listing adds `labels @> $n::jsonb`. SQLite: an empty step (so a schema version means the same migrations
  on both stores); a filtered listing adds `json_extract(labels, ?) = ?` per label and scans the prefix range, the
  whole table on every page when there is no prefix. Additive.
- Not filtered: `GET /actors/{type}/{key}/children`, `stats`, the change feed, messages, outcomes and the TUI.

Proof: the conformance module `crates/cicada/src/tests/conformance/label_filter.rs` (every backend: across types,
every label must match, pages, a value with `=` and a name with dots, no labels lists as before);
`a_database_of_schema_version_11_is_opened_and_its_actors_are_listed_by_labels` (SQLite and PostgreSQL upgrade
tests); `both_listings_filter_by_labels_and_still_take_a_prefix` and
`a_listing_refuses_a_filter_beyond_the_bounds_of_a_label` (`crates/cicada/src/tests/runtime/labels.rs`);
`both_listings_filter_by_labels_refuse_a_malformed_filter_and_say_they_applied_it` (`crates/cicada-axum/tests/api.rs`);
`both_routers_describe_the_label_filter_and_its_header_on_both_listings` (`crates/cicada-axum/tests/openapi.rs`);
`both_listings_send_a_label_filter_and_the_server_refuses_a_bad_one` and
`a_filtered_listing_fails_when_the_server_did_not_apply_the_filter_and_one_without_labels_does_not`
(`crates/cicada-client/tests/client.rs`); `labels_of_a_listing_repeat_and_split_at_the_first_equals_sign` and
`a_label_name_given_twice_or_too_many_labels_are_usage_errors_for_both_commands` (`crates/cicada-app/src/cli.rs`);
`get_actors_lists_only_the_actors_with_every_label` and
`get_actors_with_a_label_fails_against_a_server_that_ignores_the_filter` (`crates/cicada-app/tests/cli.rs`).

## 1. List actors by labels

**Where.** `docs/guide/core.md`, `List actors with their state` (or a new section after it, e.g. `List actors by
labels`), and the `Label an actor` section the `actor-labels` handoff proposed: replace its caveat "Filtering
listings by label comes in `actor-label-filter`, not this version".

**Text.** Both listings take a filter. A prefix converts into one, so `system.list_actors("runs.", None, 100)` lists
as before; add labels to list every actor of one finding or one repository, across types and levels:

```rust
let filter = ActorFilter::prefix("runs.").label("repo", "monorepo").label("finding", "fafe3eb5");
let page = system.list_actors_with_state(filter, None, 100).await?;
```

Every label must match; `ActorFilter::new()` has no prefix. A child is found by the labels it inherited. A label
beyond the bounds of a label, or more than 16, is `OpError::Invalid`. The block is from the design; a doctest would
need a new example (the runtime test `both_listings_filter_by_labels_and_still_take_a_prefix` has the same calls).

**Caveats.** On SQLite there is no index: a filtered listing scans its prefix range, and a filter without a prefix
scans the whole table on every page; give a prefix where one fits. PostgreSQL uses the GIN index of migration 12.
Only equality: no not-equal, set of values or label-present filter. The children listing, `stats`, the change feed,
messages and outcomes do not filter by labels.

## 2. The label filter over HTTP

**Where.** `docs/guide/http.md`: the table row `List addresses or state` (`GET /actors`, `GET /actors/states`), the
paragraph on `ActorClient::list_actors_with_state` / `GET /actors/states`, and `Errors and limits`.

**Text.** `GET /actors?prefix=runs.run/&label=repo=monorepo&label=finding=fafe3eb5` and `GET /actors/states?label=…`
list the actors with every label; each `label` is `name=value`, split at the first `=`, percent-encoded as any query
value. A malformed one, a bad name or value, a name twice or more than 16 is `400`. A server that applied the filter
answers with `Cicada-Label-Filter: applied`. `ActorClient::list_actors(ActorFilter::new().label("repo", "monorepo"),
None, None)` sends the labels and fails with `ClientError::Body` ("the server ignored the label filter") when the
answer lacks that header.

**Caveats.** Upgrade every server before a client filters by labels: a server before 0.34.0 ignores `label` and
lists every actor under the prefix, and so may an old node behind a load balancer during a rolling deploy. The
client refuses such an answer, but a hand-written HTTP caller must check the header itself before acting on the list
(deleting it, for example).

## 3. `get actors --label`

**Where.** `docs/guide/app.md`, where it lists the operator commands or `get actors`.

**Text.** `cicada get actors --label repo=monorepo --label finding=fafe3eb5` lists the actors with every label,
across types; it combines with `--prefix`, `--limit` and `--all`. A bad label or a name given twice is a usage error
(exit 2), for `create actor --label` too. Against a server before 0.34.0 the command fails (exit 1) rather than list
every actor.

## 4. Upgrade to 0.34.0

**Where.** `docs/how-to/upgrading.md`, the `Upgrade to 0.34.0` section from the `actor-labels` handoff, and the
paragraph under `Upgrade Cicada` that starts "Stores write schema version".

**Text.** Add to the breaking list: `list_actors` and `list_actors_with_state` (on `ActorSystem` and `ActorClient`)
take `impl Into<ActorFilter>`; a `&str`, `&String` or `String` still compiles, a call with another type that derefs to
`str` (`&Arc<str>`, `&Box<str>`) or with `p.as_ref()` in generic code adds `.as_str()` or `&*`. Migration 12 adds the
GIN index `actors_labels` on PostgreSQL and is empty on SQLite; it is additive. Upgrade every server before a client
filters by labels. In the schema paragraph: "Stores write schema version 12 …" (this replaces the 11 of the
`actor-labels` handoff).

**Caveats.** On PostgreSQL the index is built inside the migration's transaction, not `CONCURRENTLY`, so it holds
writes to `actors` while it builds, one pass over the table; on a large table plan for that pause. A schema-11 binary
refuses the migrated database.

## 5. Schema 12 in operations

**Where.** `docs/operations.md`, `Upgrading`, after the line for 0.34.0's schema 11 that the `actor-labels` handoff
proposed.

**Text.** Replace that line with one for both: "Version 0.34.0's schemas 11 and 12 add `actors.labels` and, on
PostgreSQL, the GIN index `actors_labels`; both are additive: start new nodes first, then stop old ones, and do not
restart 0.33 nodes against the migrated schema. On PostgreSQL migration 12 holds writes to `actors` while it builds
the index, one pass over the table. Children that old nodes create inherit no labels, and an old node's in-place
restart on PostgreSQL keeps the old life's labels."

## 6. Architecture

**Where.** `docs/architecture.md`: `Store requirements`, the SQL schema paragraph ("it is at version 10", 11 after
`actor-labels`); and the paragraph at "Actors are listed by address (`GET /actors`, `ActorSystem::list_actors`)" in
the HTTP contract.

**Text.** The schema is at version 12. The listings take a prefix and labels, all of which must match, and keep
their order, cursors and limit; `GET /actors` and `GET /actors/states` take `label=name=value`, repeated, and answer
`Cicada-Label-Filter: applied` when they applied one. A client that sent labels treats a `200` without the header as
an error.

## Blocking

None. No doctest, link, guarantee row or skill route breaks: `cargo test -p cicada-examples --doc`, `--test docs`
and `--test skill` pass on this branch (see Status).

## Status

All prose above is proposed text; none of it is written. No owner-prepared fixes were needed.

Checks on the branch: `cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets -- -D warnings` clean;
`cargo test -p cicada-examples --doc` 81 passed; `cargo test -p cicada-examples --test docs` 11 passed;
`cargo test -p cicada-examples --test skill` 18 passed; `cargo test --workspace` with `CICADA_PG_URL` 4477 passed,
0 failed; `CICADA_E2E=1 CICADA_E2E_ONLY=ClusterApiTest cargo test -p cicada-e2e` 11 scenarios passed;
`openspec validate actor-label-filter --strict` valid.

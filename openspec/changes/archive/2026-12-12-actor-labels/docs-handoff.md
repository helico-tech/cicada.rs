# Docs handoff for actor-labels

Version: 0.34.0, a new minor (**BREAKING**: `CreateOptions` becomes `#[non_exhaustive]` and public structs gain
`labels`). Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

- An actor has labels (ADR 0098, `adr/0098-names-labels-and-parents.md`): name and value pairs set at its create and
  fixed for its life. A name matches `[a-z][a-z0-9._-]*`, at most 100 characters; a value has 1 to 100 characters and
  no control character (NUL included); an actor has at most 16, its parent's included. The public constants are
  `cicada::runtime::limits::MAX_LABELS` (16) and `MAX_LABEL_VALUE_LENGTH` (100).
- Every create takes them: `CreateOptions::new().label("repo", "monorepo")` with `Turn::create_with`,
  `create_child_with`, `create_raw_with`, `create_child_raw_with`, `ActorSystem::create_with`, `create_actor_with`
  and `create_actor_checked_with`; a flow's `Target::create(..).label(..)` / `Target::child(..).label(..)`;
  `PUT /actors/{type}/{key}` with `"labels": {"repo": "monorepo"}`; `ActorClient::create_actor_with` and
  `HttpActorApi::create_actor_with`; a worker's report (`ActorCreateView.labels`); and
  `cicada create actor ADDR --state '{}' --label repo=monorepo --label kind=run`.
- Labels beyond the bounds fail at the call: `TurnError::Invalid` in a turn, `OpError::Invalid` outside one and `400`
  over HTTP, and a usage error (exit 2) on the command line; nothing is created or buffered. A flow's `Target` with a
  bad label fails the turn for good at the commit, as a bad pin does.
- A child (typed or raw, local or in a worker's report) has its parent's stored labels and its own, its own value
  winning; the store merges them at the commit from the parent's row, so a grandchild inherits through its parent. A
  child create whose merge has more than 16 makes the commit `Rejected` (the turn fails, nothing of it is applied),
  whether the child exists or not. An independent create, and a create outside a turn, inherit nothing. A supervisor's
  children inherit the supervisor's labels; there are no labels per child entry of a supervisor.
- An actor that exists keeps its labels, as it keeps its state, parent and pin. Two creates of one address in one turn
  with different labels: the second call is `TurnError::Invalid` (a report with both is invalid). A delete and create,
  and a restart in one commit, start a new life with the new create's labels.
- Reading: `ActorSnapshot.labels` (`get_actor`, `list_actors_with_state`), `ActorView.labels` on
  `GET /actors/{type}/{key}` and `GET /actors/states`, always written, `{}` for none, after `pinnedTo`. `cicada describe
  actor` and `cicada get actor -o json|yaml` and the TUI's describe screen show them; the tables and the TUI's actor
  facts leave them out. `GET /actors` stays address-only; filtering by labels is the next change, `actor-label-filter`.
- Wire: `labels` is optional on a create (`PUT` body, `ActorCreateView`): absent, `null` and `{}` mean none, and an
  empty map is left out, so a create without labels has the bytes of 0.33. `fixtures/leases.json` gains the valid
  `complete-request-returned-labelled-create`, the accepted `complete-request-create-labels-empty` and
  `complete-request-create-labels-null`, and the invalid `complete-request-create-label-bad-name`,
  `-label-empty-value`, `-label-control-character` and `-17-labels` (stage `conversion`).
- Names starting with `cicada.` are for Cicada's own actors; nothing checks it.
- Migration 11 of SQLite and PostgreSQL adds `actors.labels` (`TEXT NOT NULL DEFAULT '{}'`; `jsonb NOT NULL DEFAULT
  '{}'` on PostgreSQL), no index. Additive.
- `TurnLog` does not print labels; the claim and the lease body do not carry them.

Proof: `labels_are_checked_against_their_bounds` (`crates/cicada/src/runtime/limits.rs`); the conformance module
`crates/cicada/src/tests/conformance/labels.rs` (every backend); the labels in
`control_a_restart_of_an_actor_that_is_there_starts_a_new_life_in_every_field` and in the fuzz comparison
(`crates/cicada/src/tests/fuzz/compare.rs`); `a_database_of_schema_version_10_is_opened_and_its_actors_have_no_labels`
(SQLite and PostgreSQL upgrade tests); `crates/cicada/src/tests/runtime/labels.rs`;
`labels_are_optional_on_a_create_and_always_on_a_view` (`crates/cicada/src/api/tests.rs`);
`a_returned_create_carries_its_labels_and_bad_labels_fail_conversion` (`crates/cicada/src/api/leases/tests.rs`);
`crates/cicada/tests/fixtures.rs`; `put_takes_labels_get_shows_them_and_a_child_created_over_http_inherits`
(`crates/cicada-axum/tests/api.rs`); `a_labelled_create_is_read_back_and_bad_labels_are_bad_requests`
(`crates/cicada-client/tests/client.rs`); `a_labelled_send_creates_its_target_with_labels_and_a_label_without_a_create_fails`
(`crates/cicada-actors/tests/flow.rs`); `labels_of_a_create_repeat_and_split_at_the_first_equals_sign`
(`crates/cicada-app/src/cli.rs`) and `an_actor_created_with_labels_shows_them_and_a_bad_label_is_a_usage_error`
(`crates/cicada-app/tests/cli.rs`).

## 1. Labels on a create

**Where.** `docs/guide/core.md`, a new section after `Pin an actor to an executor`, e.g. `Label an actor`.

**Text.** A key identifies an actor; labels say what it is about. Give them at the create:

```rust
let options = CreateOptions::new().label("workflow", "sigrid").label("repo", "monorepo");
turn.create_child_with(&fetch, &FetchState::default(), options)?;
```

A child has its parent's labels and its own; its own value wins (`kind=run` on the parent, `kind=fetch` on the child
gives the child `kind=fetch`), and a grandchild inherits through its parent. An independent create inherits nothing.
Bounds: a name matches `[a-z][a-z0-9._-]*` (the type-name rule), at most 100 characters; a value has 1 to 100
characters and no control character; at most 16 per actor, inherited ones included. A bad label fails the call with
`TurnError::Invalid` (outside a turn `OpError::Invalid`); a child whose own and inherited labels are more than 16 makes
the commit rejected, so the turn fails. Read them on `ActorSnapshot::labels`. Names starting with `cicada.` are for
Cicada's own actors. A doctest block would need a new example; the code above is from
`crates/cicada/src/tests/runtime/labels.rs` and the doc comment of `CreateOptions`.

**Caveats.** Labels cannot change: an actor that exists keeps its own on a later create, as it keeps its pin; keep a
changing fact in state. Two creates of one actor in one turn must agree on their labels. Filtering listings by label
comes in `actor-label-filter`, not this version.

## 2. Labels in a flow

**Where.** `docs/guide/actors.md`, `Sending to actors`, next to `Target::pinned_to`.

**Text.** `Target::child(&run, &initial).label("finding", id)` creates the child with that label and the run's labels;
chain it like `pinned_to`, once per label. A label on `Target::existing` fails the turn for good; labels are not saved
in the journal, so replay creates nothing and checks nothing.

## 3. Labels over HTTP and the command line

**Where.** `docs/guide/http.md`, `HTTP API` (the create body, near `pinnedTo`), `Errors and limits`, and the paragraph
on `/leases/complete` report creates; `docs/guide/app.md` if it lists `create actor` options.

**Text.** A create body may carry `"labels": {"repo": "monorepo"}`; absent, `null` or `{}` mean none. Labels beyond
their bounds are `400`. `GET /actors/{type}/{key}` and `GET /actors/states` always write `labels` after `pinnedTo`,
`{}` for none. A worker's report may carry `labels` on each create, with the same rules; a child create gets the leased
actor's labels at the commit. On the command line: `cicada create actor runs.run/x --state '{}' --label repo=monorepo
--label kind=run`, split at the first `=`; a bad label is a usage error (exit 2). `describe actor` and `get actor -o
json` show them; the tables do not.

**Caveats.** Upgrade servers before clients and workers that send labels: a 0.33 server answers a `PUT` with labels
with `400` (unknown field) and refuses a report whose creates carry labels.

## 4. Names, labels and parents in the design guide

**Where.** `docs/guide/design.md`, `Choose actors and identities`.

**Text.** A key identifies an actor and must be stable across retries; it no longer has to describe the actor. Labels
describe it (what read, which repository, which workflow) and are inherited by children, so a child's key can be short.
The parent says where an actor came from and owns its life. Prefer `runs.fetch/<short id>` with labels
`workflow=sigrid, repo=monorepo` over packing those into the key.

## 5. Upgrade to 0.34.0

**Where.** `docs/how-to/upgrading.md`, a new `Upgrade to 0.34.0` above `Upgrade to 0.33.3`.

**Text.** Breaking for Rust code: `CreateOptions` is `#[non_exhaustive]`, so `CreateOptions { pinned_to }` becomes
`CreateOptions::new().pinned_to(node)` (or `let mut o = CreateOptions::new(); o.pinned_to = ...`). `ActorRecord`,
`ActorSnapshot`, `ActorView`, `ActorCreate` (built for `ActorSystem::complete_turn`), `CreateActorRequest` and
`ActorCreateView` gain `labels: BTreeMap<String, String>`: add `labels: Default::default()` to struct literals, `..`
to patterns that name every field. Migration 11 adds `actors.labels` with `{}` for every existing actor; it is
additive, no maintenance window: start the new nodes before stopping the old ones. Upgrade servers before clients and
workers that send labels.

**Caveats.** While schema-10 nodes still run, they create actors without labels, so a child they create inherits
none, and a restart of an actor in one commit by such a node on PostgreSQL keeps the old life's labels. A schema-10
binary refuses the migrated database, so it cannot restart or roll back.

## 6. The schema version in the upgrade guide

**Where.** `docs/how-to/upgrading.md`, the paragraph under `Upgrade Cicada` that starts "Stores write schema version
10".

**Text.** "Stores write schema version 11 and apply any missing migrations in place when they open a database." The
rest of the paragraph stays.

## 7. Schema 11 in operations

**Where.** `docs/operations.md`, `Upgrading`, after the line for 0.33.0's schema 10 ("Version 0.33.0's schema 10 only
adds `actors.last_turn_at` …").

**Text.** "Version 0.34.0's schema 11 only adds `actors.labels` and is additive: start new nodes first, then stop old
ones, and do not restart 0.33 nodes against the migrated schema. Children that old nodes create inherit no labels, and
an old node's in-place restart on PostgreSQL keeps the old life's labels."

## 8. Architecture

**Where.** `docs/architecture.md`: `Store requirements`, the paragraph on the SQL schema ("it is at version 10");
`Domain language`; `HTTP contract`, the paragraph on actor views and `pinnedTo`.

**Text.** The schema is at version 11; migration 11 adds `actors.labels`, a JSON object (`jsonb` on PostgreSQL), `{}`
by default, no index. Domain language: a label is a name and value pair on an actor, fixed at its create; a child
inherits its parent's at the commit, its own value winning; at most 16. The HTTP contract: `labels` is optional on a
create and on a report's create (absent, `null`, `{}` mean none; left out when empty) and always written on an actor
view, after `pinnedTo`. A node's `label` (ADR 0048) is another thing: one display string of a node's configuration.

## Blocking

None. `cargo test -p cicada-examples --doc`, `--test docs` and `--test skill` pass on this branch: no doc block builds
the changed structs.

## Status

Passed on this branch: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets` (with and without
`--all-features`, `-D warnings`); `cargo test --workspace` with `CICADA_PG_URL` (4438 passed, 0 failed);
`cargo test -p cicada-examples --doc`, `--test docs` and `--test skill`; `cargo test -p cicada --test fixtures`;
`cargo test -p cicada-conformance --test app_worker`; the E2E classes `ClusterApiTest` (11 passed) and
`SampleExecutorTest` (7 passed); `openspec validate actor-labels --strict`. Generated and committed:
`docs/openapi.json`, `docs/reference/cli.md`. All prose above is proposed text; no protected file was edited.

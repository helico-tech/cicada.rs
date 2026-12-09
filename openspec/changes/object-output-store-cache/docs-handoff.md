# Docs handoff for object-output-store-cache

With its grouped sibling `object-output-store-expire` (ADR 0083): one handoff covers both.

Version: 0.33.3. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`cicada-containers`, feature `objects`; nothing breaks, the layout of ADR 0095 is unchanged.

- `ObjectOutputStore` remembers in memory, per value and its clones, for up to 1024 containers (a new one past that
  drops the one used longest ago), the end of each log a call learned after reading `gen`: the generation, cursor, line
  count and next page key. A new value (`ObjectOutputStore::new`), as after a restart of the node, remembers nothing.
  - `append_logs` whose `after` is the remembered cursor of the generation it reads: 3 requests, no list (read `gen`,
    create the page, read `gen`), instead of 6.
  - `log_end`: read `gen`, then a `head` of the remembered next page: 2 requests, no list, while it is absent; when
    another value appended there, it lists as before (5 in all) and remembers the new end.
  - Safety, for users: a stale end only ever gives `Conflict`, which stores nothing; a line is never lost or repeated.
    `log_end` is as exact as before.
  - The entry goes on a collision with another call's page, a restart, an error other than a `Conflict` found by a
    listing, a generation that is gone or another, and on `remove` and `expire` of that container by this value. A
    `Conflict` found by a listing keeps the end the listing learned.
- `ObjectOutputStore::with_retention_days(NonZeroU32) -> Self` and `ObjectOutputStore::expire(&self) -> Result<u64,
  OutputError>`, as on `FolderOutputStore`. A store method, not a trait method.

Tests, all in `crates/cicada-containers/src/outputs/objects/tests.rs`: `each_call_makes_the_requests_of_the_table` (warm
and cold counts), `two_values_as_two_nodes_keep_each_line_once`,
`a_remove_by_another_value_makes_a_remembered_append_a_conflict_that_writes_nothing`,
`a_generation_changed_during_a_remembered_append_lists_and_conflicts`, `an_error_drops_the_remembered_end`,
`more_containers_than_the_bound_drop_the_one_used_longest_ago`, `clones_share_the_remembered_ends`,
`archiver_rounds_cost_fewer_requests_with_a_remembered_end`, `two_archivers_with_two_values_store_every_line_once`,
and for expire `expire_removes_containers_past_the_retention`, `expire_keeps_a_long_live_log`,
`expire_removes_a_container_of_dead_objects_and_leaves_what_is_not_a_container`,
`expire_keeps_a_container_written_before_its_second_look_and_skips_one_removed` and
`a_failed_removal_lets_expire_remove_the_rest_and_names_no_key`. The rustdoc of `ObjectOutputStore` (Remembered ends,
Requests, Expiry) and of `expire` hold the reference text. No guarantee row changes.

## 1. Requests, and one value per node

**Where.** `docs/guide/containers.md`, `Share outputs between nodes`, the **Requests** bullet.
**Text.** From 0.33.3 a value remembers each log's end in memory; clones share it, a new value or a restart of the node
starts cold. So give one value (or its clones) to the `LogArchiver` and the container actors of a node. Counts:
`log_end` 4 cold (1 when nothing is stored), 2 with a remembered end, 5 when another value appended after it;
`append_logs` 6 cold (5 for the first), 3 with a remembered end; the other calls as before. A running container costs 2
requests per idle archiver round (2 s) and no list, instead of 4 with 2 lists; a round that stores a page 5, instead of
10; the first round of a new value that stores a page 7. Each further page of a round 3. Drop "There is no cache".
**Caveats.** The memory is per process: two nodes each pay one cold round per container after a restart. A stale end
costs a `Conflict` round, never a lost or repeated line.

## 2. Expire on an object store

**Where.** `docs/guide/containers.md`, `Share outputs between nodes`: the **No expire** bullet becomes **Expire**.
**Text.** From 0.33.3 give the store a retention with `with_retention_days(days)` and call `expire()` from an app task,
as for `FolderOutputStore` (link `#retention`). It removes, as `remove` does, each container under
`<prefix>/containers/` whose newest object, by the `last_modified` the object store lists, is at least that many days
old, and gives the count; without a retention it gives 0 and makes no request. It reads no object: per run one list of
`<prefix>/containers/` (a request per 1000 objects kept), and per old container a second list just before its removal,
then 3 requests and the deletes. A long, live log stays, as its newest page is new. A container written between the
two lists stays; one already gone is not counted. Keys under `containers/` that the store does not make, `probes/`
and other data stay. Errors name the container by its safe name. A lifecycle rule by age on the bucket is no
substitute: it deletes old pages of a live log.
**Caveats.** No lock: a write that lands between the second list and the removal is lost, and so are the outputs of a
running container that stays quiet for the days, so choose days longer than the longest quiet run. An append that
overlaps the removal gets `Conflict` and writes nothing, on any node; the archiver then stores the running container's
log again from its start in a new generation. Every node that runs the task lists the whole prefix: run it on one node,
or at a longer period; several at once are safe, and their counts may then include a container another removed. Times
are the object store's against the node's clock; a time in the future keeps the container.

## 3. Retention: the limit and the paragraph on outputs whose actor is gone

**Where.** `docs/guide/containers.md`, `Retention`: the limit bullet "An actor deleted before its due time ..." (it says
`ObjectOutputStore` keeps them until `remove`), and the paragraph **Folders whose actor is gone**.
**Text.** The limit bullet: `FolderOutputStore` and, from 0.33.3, `ObjectOutputStore` expire them, as below; a store of
your own lists them itself. The paragraph gains the object store: the same `with_retention_days(days)` and `expire()`
in an app task, last write as the object store lists it (see `Share outputs between nodes`). A `no_run` doctest is
optional; if wanted, the existing `FolderOutputStore` block works with `ObjectOutputStore::new(Arc::new(store),
"outputs").with_retention_days(days)` in place of the folder store (not compiled for this handoff).

## 4. Upgrade to 0.33.3

**Where.** `docs/how-to/upgrading.md`, a new section `Upgrade to 0.33.3` above `Upgrade to 0.33.2`.
**Text.** Version 0.33.3 breaks no API, and the store schema, the HTTP API, the guarantees and the contracts do not
change. `ObjectOutputStore` makes fewer requests (it remembers each log's end per value) and gains
`with_retention_days` and `expire`. The layout of ADR 0095 does not change, so 0.33.2 and 0.33.3 nodes can share a
prefix, the old ones at the old costs; an `expire` on a new node also removes old containers that old nodes left. Give
one store value to the archiver and the container actors of a node.

## 5. Architecture row

**Where.** `docs/architecture.md`, the `cicada-containers` row, at `ObjectOutputStore behind objects`.
**Text.** Add: it remembers each log's end per value, so an append after it and an idle `log_end` list nothing, and
has `expire` for containers whose newest object is older than a retention.

## Blocking

None. No doc block, link, anchor, guarantee row or skill route breaks: the API is additive.

## Status

Ran: `cargo fmt --all --check`; `cargo clippy -p cicada-containers --all-targets --all-features -- -D warnings`;
`cargo test -p cicada-containers --all-features` (441 passed); `cargo check -p cicada-containers` with none and with
each of `testing`, `docker`, `objects`, `objects-aws`, `objects-azure` alone; `cargo test --workspace` (4400 passed,
0 failed, without `CICADA_PG_URL`); `cargo test -p cicada-examples --doc` (81) and `--test docs` (11);
`openspec validate object-output-store-cache --strict`. All pass. All the text above is proposed; no prose is written yet. ADR
0095 keeps its 0.33.2 costs and its "no expire" as history (design, open question 1: no status note).

# Docs handoff for projection-changes

Version: 0.36.3. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A page that shows a projection's rows hears when to read them again (ADR 0102). All additive; nothing breaks. It
builds on the prose `app-projections`, `projection-api` and `projection-remove` handed off; write those first.

- Core: `DeclaredProjection::changes() -> ProjectionChanges` (`system.projection(name)?.changes()`), a stream of the
  new `cicada::projection::ProjectionChange`, `#[non_exhaustive]`: `Changed { source: ActorAddress }` (the variant is
  `#[non_exhaustive]` too) and `Resync`. The hints come from this node's own runner of the projection, not from the
  store: no table, no `NOTIFY`.
  - First item: `Resync`.
  - `Changed { source }`: after a write that replaced the source's rows while this node's version is the one reads
    serve (the highest complete version, or this node's own while none is complete, so during a first build too);
    for a source found deleted, whatever version this node builds (the delete took its rows from every version); and
    for a failing actor that a scan no longer finds behind because another node wrote its current rows.
  - `Resync`: when a scan finds that the version reads serve, or whether it is complete, changed since the last scan
    (this node's own completion is sent at once; another node's completion, a lower version completed by an older node
    during a first build, and an operator's removal at the start of this node's next scan: within about 60 seconds
    while scans are short, later while a long scan runs); at the end of the scan that follows a store error or a
    `Resync` of the actor feed; and to a reader that falls more than 1,024 hints behind.
  - Nothing for a write the store refuses as stale, and nothing for the writes of a version built beside a complete
    older one: reads do not return them.
  - The stream ends after a last `Resync` when a newer version completes and this node's runner stops; and when the
    node stops (at the start of `stop`). While no runner runs (the node not started, stopping or stopped, or its runner
    stopped) the stream ends at once without an item.
  - Under `TestActors` the scans of `run_until_idle` send the hints as the runner does, and a stream lasts until the
    node stops. They have no change feed and a scan finds no deleted actor, so a deleted source sends no `Changed`
    there.
- HTTP, on both routers (`actor_api` and `actor_api_read`), `operator` scope: `GET /projections/{name}/changes`,
  Server-Sent Events framed as `GET /changes` frames its own: `event: resync` with `data: {}` first, `event: changed`
  with `data: {"source":"<canonical address>"}`, no `id` or `retry`, no replay, a `: keep-alive` comment after each
  15 seconds without output, `Cache-Control: no-cache` and `X-Accel-Buffering: no`. `404 no-such-projection` for a name
  the serving node does not declare, before any stream. While no runner runs: `200` with a body that ends at once and
  holds no event, so a browser's `EventSource` connects again after its retry delay, possibly to another node (a `503`
  would make it give up). `docs/openapi.json` has `streamProjectionChanges`.
- Client: `ActorClient::projection_changes(name) -> ClientResult<Option<ProjectionChangeStream>>`, a stream of the new
  `cicada_client::ProjectionChange { Changed { source }, Resync }` (`#[non_exhaustive]`) with the timeouts and the
  errors (`ChangeStreamError`) of `ActorClient::changes`; `None` for `404 no-such-projection`; a server without the
  route (a plain `404`) is an error.
- Proof: `crates/cicada/src/tests/runtime/projection_changes.rs` (every scenario of the core, on virtual time);
  `crates/cicada-axum/tests/projections.rs` (`both_routers_stream_a_first_resync_then_the_changed_source_until_the_node_stops`,
  `a_node_that_runs_no_runner_answers_200_with_a_body_that_ends_at_once`, and the 404 in
  `a_name_the_node_does_not_declare_is_404_no_such_projection`); `crates/cicada-client/tests/projections.rs`
  (`the_client_follows_a_projections_hints_until_the_node_stops`, and `None` and the plain 404 in
  `a_missing_projection_is_none_and_a_server_without_the_routes_an_error`).
- Rustdoc: `DeclaredProjection::changes`, `ActorClient::projection_changes` (with a `no_run` example), and the route's
  row and a sentence in "Change hints" of the crate docs of `cicada-axum`.

## 1. The stream in the HTTP guide

**Where.** `docs/guide/http.md`, the route table under `HTTP API` (the rows of the projection routes from
`projection-api`'s handoff), and a new subsection after `Follow changes over HTTP`, e.g. `Follow a projection`.
**Text.** Add the row `GET /projections/{name}/changes`: `200 text/event-stream`, `404 no-such-projection`. Then:

A page that shows a projection's rows opens `GET /projections/{name}/changes` and reads its rows again on every event:

```text
GET /projections/code-findings/changes

event: resync
data: {}

event: changed
data: {"source":"sigrid.repo/monorepo"}
```

`changed` names the source actor whose rows changed in the version reads serve (a deleted one too); `resync` asks for a
full read, and is always the first event. The serving node's own runner sends them, only after the rows a read returns
changed, so a read after an event sees the change (unlike `GET /changes`, whose hint can come before the rows). Read
again after a short pause (debounce): one commit can send several events, and right after a node starts a reader may
get up to three `resync` events in a row (the stream's first, the first scan's, and the one after the end of the scan
that follows the actor feed's first `Resync`), which a debounce absorbs. When the stream closes, open it again after a
few seconds, also after a `404`, which a rolling deploy that adds the projection can answer for a while. From Rust,
`ActorClient::projection_changes(name)` gives the same stream (`None` for the `404`); the example in its rustdoc shows
the loop.
**Caveats.**
- A node that is not started, or whose runner stopped (a newer version completed), answers empty streams for as long
  as it runs, so a browser connects again every few seconds there.
- During a rolling upgrade that raises `VERSION`, a page on a newer node gets no `changed` while the new version builds
  beside the old one, then one `resync` when it completes: a rebuild's time of quiet, then a full read.
- Not promised: a hint when one commit deletes an actor and creates it again at the same address while the node builds
  beside an older complete version; the served version loses the old life's rows without a `changed` until the next
  `resync`.
- No replay and no `id`: a page that connects again reads its rows.

## 2. The core guide

**Where.** `docs/guide/core.md`, the projections section (from `app-projections`' handoff), after reading rows.
**Text.** One paragraph: `system.projection(name)?.changes()` gives the same hints as a `Stream` of
`ProjectionChange::{Changed { source }, Resync}`; the rules of section 1 apply. Under `TestActors`, `run_until_idle`
sends the hints of its scans, so a test can follow them on virtual time; a deleted source sends no `Changed` there.

## 3. Stopping a node in the operations guide

**Where.** `docs/operations.md`, `Streams and proxies`.
**Text.** Add: `GET /projections/{name}/changes` is an open stream too, behind the same proxy rules as `GET /changes`.
Unlike `GET /changes`, stopping the node ends it, at the start of the stop, so `serve`'s drain does not wait for it;
the browser connects again, to another node behind the balancer.

## 4. The HTTP contract in the architecture

**Where.** `docs/architecture.md`, `HTTP contract` (and the projections part of it from `projection-api`'s handoff).
**Text.** One line for `GET /projections/{name}/changes`: Server-Sent Events of `resync` and `changed {source}`, sent
by the serving node's own runner only after the rows reads serve changed; ends when that runner or the node stops; an
empty `200` while no runner runs; `404 no-such-projection` for a name the node does not declare.

## Blocking

None.

## Status

Checks run and passing: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`;
`cargo test --workspace` with PostgreSQL (4,988 passed, 0 failed), which includes `cicada-examples --test docs` and
`--test skill`; `cargo check` of `cicada`, `cicada-axum` and `cicada-client` without features; `openspec validate
projection-changes --strict`. All prose above is proposed text; none is written yet.

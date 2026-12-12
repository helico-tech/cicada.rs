# Design

A stream of hints per declared projection, sent after the rows that reads serve changed (ADR 0102), in the core, over
HTTP and in the client. Split from `projection-api` after its design review 1, with its findings B1 and B2. Version:
the batch's unreleased version; nothing breaks.

## Decisions

1. **Hints from the node's own runner.** Every node with a store runs every projection it declares and so sees every
   change: a hint needs no store table and no `NOTIFY`. `system.projection(name).changes()` gives a
   `ProjectionChanges` stream of `#[non_exhaustive]`
   `ProjectionChange::Changed { source }` and `Resync`, first `Resync`. Not taken: a `NOTIFY` per write (a store
   change, while every node writes the same rows anyway); the actor feed alone (its hint can come before the rows).

2. **Only for the rows that reads serve** (`projection-api` review, B1). Reads serve the highest complete version,
   or the node's own while none is complete (`app-projections` decision 5). So a runner sends `changed` after a
   `replace_rows` that answered `Replaced` only while its own version is the one reads serve, a first build included
   (round 1, B1). A source actor's change hint that finds the actor gone sends `changed` whatever version the runner
   builds, as the delete took that actor's rows from every version, the served one too (round 2, B1). And when a full
   scan drops a failing actor from the failing set because it is no longer behind (`app-projections` decision 4:
   another node wrote its current rows), the runner sends `changed` for it while its version is the served one, as
   this node never wrote those rows itself (round 3, B1). Not promised: a
   hint when one commit deletes an actor and creates it again at the same address while the runner builds beside an
   older complete version; the served version loses the old life's rows without a `changed` until the next `resync`.

   **Resync.** Each scan notes the version reads serve and whether it is complete; when either differs from the last
   scan's, the runner sends `resync` (round 2, B2). That one rule covers its own version completing (sent at once,
   without waiting for the scan), another node completing this or another version, a lower version completed by an
   older node during a first build, and an operator's removal (`projection-remove`), each at the start of the next
   scan: within 60 seconds while scans are short, later while a long scan runs, as nothing restarts one (round 3,
   note 2).
   It also sends `resync` after the scan that follows a `Resync` of the actor feed or a store error that ended a scan
   or a hint's handling (another node may have written meanwhile; round 1, B3), and to a reader that lags. While its
   version builds beside a complete older one, its writes send nothing: they are not what a read returns. `Stale`
   sends nothing; the newer state's write does. So during a rolling upgrade a page on a newer node gets no hint until
   the new version completes and then one `resync` (decided in the loop: a rebuild's time, then a full read).

3. **No runner, no stream** (`projection-api` review, B2). The node keeps a hub per declared projection. A runner
   that stops because a newer version completed sends `resync` and then ends its streams, as reads on its node now
   serve the newer version (round 1, B2); every stream ends when the node stops (`serve`'s drain included), as `GET
   /changes` does not. A request while the runner does not run (a system not started, a node stopping, a runner
   stopped) answers `200` with a stream that holds no event and ends at once, so a browser's `EventSource` connects
   again after its retry delay, possibly to another node; a `503` would make it give up. Under `TestActors` the scans
   of `run_until_idle` publish to the hub as a runner does, and a stream lasts as long as the system, so a test sees
   the hints on virtual time (round 1, B4). A scan finds no deleted actor, so under `TestActors` a deleted source sends
   no `changed`; the rustdoc of `changes()` says so (round 2, note 1).

4. **The route.** `GET /projections/{name}/changes` on both routers, scope `operator`, 404 for a name the node does
   not declare: Server-Sent Events as `GET /changes` writes them (`change-feed-http`): `resync` with `{}` first,
   `changed` with `{"source": "<address>"}`, no `id`, no replay, the same keep-alive. `ActorClient::
   projection_changes(name)` answers `Ok(None)` for `no-such-projection` (as `rows` does), and otherwise a stream of a
   new `cicada_client::ProjectionChange { Changed { source: ActorAddress }, Resync }`, `#[non_exhaustive]`, with the
   errors of `ChangeStream`, as the client's own `Change` is for actors (round 2, note 2); its rustdoc says to wait
   before connecting again after an empty stream. ADR 0102's HTTP part names the stream already (`projection-api`'s
   rework); nothing is left to add there. The builder adds the route to the table in `crates/cicada-axum/src/lib.rs`
   and a sentence to its "Change hints" paragraph (round 2, note 4).

## Breakage

- Nothing breaks: a new route, client method and core stream. `docs/openapi.json` is regenerated. No E2E step (the
  sample service declares no projection); the batch gate's class for the HTTP crates is `ClusterApiTest`.
- Handoff: the stream in the HTTP guide and its route table, how a page uses it (read again on `changed` and `resync`,
  debounced, as one commit can send several; open a closed stream again after a delay, a `404` included, which a
  rolling deploy that adds a projection can answer), the rolling upgrade's quiet time; a host that is not started or
  whose runner stopped answers empty streams for as long as it runs, and a browser connects again every few seconds
  (round 2, note 5); the case of a delete and create in one commit; the "Streams and proxies" section of
  `docs/operations.md`, as stopping a node ends this stream, unlike `GET /changes`, and the HTTP contract in
  `docs/architecture.md` (round 3, note 4).

## Design review

Round 1 (`projection-changes.design.1`, not yet): B1 hints during a first build; B2 `resync` before a stopped
runner's streams end, an empty answer with no event; B3 `resync` after a scan that follows a store error; B4 hints
under `TestActors`. Notes taken: reopening and debouncing in the handoff, ADR 0102 complete, the client's item type,
another node's completion.

Round 2 (`projection-changes.design.2`, not yet): B1 a deleted source sends `changed` whatever the version, a delete
and create in one commit not promised; B2 one rule: a scan that finds another served version or completeness sends
`resync`. Notes taken: no delete hints under `TestActors`, the client's own type and its `None`, the 404's scenario,
the router's rustdoc, empty streams in the handoff.

Round 3 (`projection-changes.design.3`, not yet): B1 `changed` for a failing actor that another node wrote, when a
full scan drops it. Notes taken: the requirement states the one rule and whose completion, "at the start of the next
scan" instead of 60 seconds, the core stream's type and `#[non_exhaustive]`, two more places in the handoff, a
scenario for an operator's removal. The fix was one rule with its scenario, so no round 4.

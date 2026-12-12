# Design

A stream of hints per declared projection, sent after the rows that reads serve changed (ADR 0102), in the core, over
HTTP and in the client. Split from `projection-api` after its design review 1, with its findings B1 and B2. Version:
the batch's unreleased version; nothing breaks.

## Decisions

1. **Hints from the node's own runner.** Every node with a store runs every projection it declares and so sees every
   change: a hint needs no store table and no `NOTIFY`. `system.projection(name).changes()` gives
   `ProjectionChange::Changed { source }` and `Resync`, first `Resync`. Not taken: a `NOTIFY` per write (a store
   change, while every node writes the same rows anyway); the actor feed alone (its hint can come before the rows).

2. **Only for the rows that reads serve** (`projection-api` review, B1). Reads serve the highest complete version,
   or the node's own while none is complete (`app-projections` decision 5). So a runner sends `changed` only while its
   own version is the one reads serve, a first build included (round 1, B1): after a
   `replace_rows` that answered `Replaced`, and after a source actor's change hint found the actor gone (its rows went
   in the delete's transaction). It sends `Resync` when its version completes, when a scan finds it completed by
   another node (within 60 seconds), after the scan that follows a `Resync` of the actor feed or a store error that
   ended a scan or a hint's handling (another node may have written meanwhile; round 1, B3), and to a reader that
   lags. While its version
   builds beside a complete older one, it sends nothing: its writes are not what a read returns. `Stale` sends
   nothing; the newer state's write does. So during a rolling upgrade a page on a newer node gets no hint until the new
   version completes and then one `resync` (decided in the loop: a rebuild's time, then a full read).

3. **No runner, no stream** (`projection-api` review, B2). The node keeps a hub per declared projection. A runner
   that stops because a newer version completed sends `resync` and then ends its streams, as reads on its node now
   serve the newer version (round 1, B2); every stream ends when the node stops (`serve`'s drain included), as `GET
   /changes` does not. A request while the runner does not run (a system not started, a node stopping, a runner
   stopped) answers `200` with a stream that holds no event and ends at once, so a browser's `EventSource` connects
   again after its retry delay, possibly to another node; a `503` would make it give up. Under `TestActors` the scans
   of `run_until_idle` publish to the hub as a runner does, and a stream lasts as long as the system, so a test sees
   the hints on virtual time (round 1, B4).

4. **The route.** `GET /projections/{name}/changes` on both routers, scope `operator`, 404 for a name the node does
   not declare: Server-Sent Events as `GET /changes` writes them (`change-feed-http`): `resync` with `{}` first,
   `changed` with `{"source": "<address>"}`, no `id`, no replay, the same keep-alive. `ActorClient::
   projection_changes(name)` gives a stream of `ProjectionChange { Changed { source }, Resync }`, as `changes` does
   for actors; its rustdoc says to wait before connecting again after an empty stream. ADR 0102's HTTP part names the
   stream already (`projection-api`'s rework); nothing is left to add there.

## Breakage

- Nothing breaks: a new route, client method and core stream. `docs/openapi.json` is regenerated. No E2E step (the
  sample service declares no projection); the batch gate's class for the HTTP crates is `ClusterApiTest`.
- Handoff: the stream in the HTTP guide and its route table, how a page uses it (read again on `changed` and `resync`,
  debounced, as one commit can send several; open a closed stream again after a delay, a `404` included, which a
  rolling deploy that adds a projection can answer), the rolling upgrade's quiet time.

## Design review

Round 1 (`projection-changes.design.1`, not yet): B1 hints during a first build; B2 `resync` before a stopped
runner's streams end, an empty answer with no event; B3 `resync` after a scan that follows a store error; B4 hints
under `TestActors`. Notes taken: reopening and debouncing in the handoff, ADR 0102 complete, the client's item type,
another node's completion.

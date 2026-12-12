# Design

An operator removes a projection the app no longer declares (ADR 0102, `projection-store`'s "Not done"): one store
operation, one route and one command, like `cicada delete type`. Version: the batch's unreleased version; nothing
breaks.

## Decisions

1. **`remove_projection(name)`** on the private `Backend`, in `Store` with the name check of `projection-store`
   decision 7: in one transaction, under the exclusive advisory lock of the name on PostgreSQL (as
   `complete_projection` takes it), it deletes the rows, then the source rows, then the `projections` rows of every
   version of `name`, the order the other deletes keep. `Removed { versions }` with the count of versions, or
   `NotFound` when none is there. Checked by the conformance suite on the three stores, a writer that waits on the lock
   included. `ActorSystem::remove_projection(name)` calls it and answers a `RemoveProjectionResult`: `Removed {
   versions }`, `NotFound`, or `Declared` while this node declares the name, checked in the core, as
   `RemoveTypeResult` does for a type with actors (review B1).

2. **Who may still declare it** (to decide). The store does not record which nodes declare a projection. So the
   route refuses only while the serving node declares the name (`409`, as `cicada delete type` while actors exist).
   Another node that still declares it is running: its next scan (within 60 seconds) finds every actor behind and
   builds the version again, as its runner reads `projection_versions` at every scan (`app-projections` decision 2),
   which costs a rebuild and loses nothing. A completion of that node that lands just after the removal inserts the
   version complete with no rows; readers get `complete: true` with rows missing until that node's next scan writes
   them: accepted, as the removal of a projection a node still runs is the operator's mistake (review B2). The guide
   says: remove a projection after every node runs without it. Not taken: the declared names on the node row, which
   has a heartbeat already (a new column, and a race between the check and the delete, for one operator command).

3. **The route and the command.** `DELETE /projections/{name}` on the full router, scope `operator`: `200
   {"versions": n}` (as `POST …/mailbox/purge` answers `{purged}`), `404` when no version exists or for a name the
   bounds refuse (as `DELETE /types/{name}`), `409` while this node declares it. `ActorClient::
   remove_projection(name)` and `cicada delete projection <name>`, which prints the count of versions removed. The
   read-only router has no delete. `docs/openapi.json` and `docs/reference/cli.md` are regenerated.

## Breakage

- Nothing breaks: a backend operation, a route, a client method and a command, all new. No E2E step: the sample
  service declares no projection; the batch gate's class for the HTTP crates is `ClusterApiTest`.
- Handoff: removing a projection in the operations guide, with the rule of decision 2; the route in the route table
  of `docs/guide/http.md`.

## Design review

Round 1 (`projection-remove.design.1`, not yet): B1 `200` with the count, the core's method and result, the `409`
check in the core; B2 another node that declares it rebuilds at its next scan, and a late completion is accepted;
B3 a bad name is `404`. Notes taken: the cost of a record of declaring nodes, the spec's titles and capabilities,
out of scope, ADR 0102's consequence, the route table. Q1 decided in the loop: `GET /projections` lists only declared
projections; leftovers are out of scope.

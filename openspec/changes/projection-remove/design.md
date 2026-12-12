# Design

An operator removes a projection the app no longer declares (ADR 0102, `projection-store`'s "Not done"): one store
operation, one route and one command, like `cicada delete type`. Version: the batch's unreleased version; nothing
breaks.

## Decisions

1. **`remove_projection(name)`** on the private `Backend`, in `Store` with the name check of `projection-store`
   decision 7: in one transaction, under the exclusive advisory lock of the name on PostgreSQL (as
   `complete_projection` takes it), it deletes the rows, then the source rows, then the `projections` rows of every
   version of `name`, the order the other deletes keep. `Removed { versions }` with the count of versions, or
   `Absent` when none is there, as `RemoveTypeResult` names it (round 3, note 3). Checked by the conformance suite on the three stores, a writer that waits on the lock
   included. An actor's delete and a removal take different locks over the same rows and can deadlock on PostgreSQL;
   the store's re-run of a transaction (8 tries) covers it, as for a completion (round 2, note 3). A writer that waited
   on the name's lock writes after the removal: it creates the version again, not complete, with its actor's rows, as
   a running node's next write would anyway. `ActorSystem::remove_projection(name)`, in `cicada::projection`, answers
   a `RemoveProjectionResult`: `Removed { versions }`, `Absent`, or `Declared` while this node declares the name,
   checked in the core, as `RemoveTypeResult` does for a type with actors (review B1). A name the bounds refuse is
   `Absent` from the core, which checks it before the store: no projection can have it (round 2, note 2).

2. **Who may still declare it** (decided in the loop, under the owner's standing yes). The store does not record which nodes declare a projection. So the
   route refuses only while the serving node declares the name (`409`, as `cicada delete type` while actors exist).
   Another node that still declares it is running: its next scan (within 60 seconds) finds every actor behind and
   builds the version again, as its runner reads `projection_versions` at every scan (`app-projections` decision 2),
   which costs a rebuild and loses nothing; a runner that had stopped because a newer version completed rebuilds only
   after its node restarts (round 3, note 2). A scan of that node that ran across the removal still completes its
   version, without the rows it wrote before the removal; readers get `complete: true` with rows missing until that
   node's next scan writes them: accepted, as the removal of a projection a node still runs is the operator's mistake (review B2). The guide
   says: remove a projection after every node runs without it. Not taken: the declared names on the node row, which
   has a heartbeat already (a new column, and a race between the check and the delete, for one operator command).

3. **The route and the command.** `DELETE /projections/{name}` on the full router, scope `operator`: `200
   {"versions": n}` (as `POST …/mailbox/purge` answers `{purged}`), `404` with the problem type `no-such-projection`
   for `Absent` (as `DELETE /types/{name}` answers `no-such-type`), `409` with `projection-declared` for `Declared`
   (round 2, B1): the client tells them apart by type, so a server without the route, which answers `not-found`, is
   not taken for an absent projection. `ActorClient::
   remove_projection(name)` and `cicada delete projection <name>`, which prints the count of versions removed. The
   read-only router has no delete. `docs/openapi.json` and `docs/reference/cli.md` are regenerated.

## Breakage

- Nothing breaks: a backend operation, a route, a client method and a command, all new. No E2E step: the sample
  service declares no projection; the batch gate's class for the HTTP crates is `ClusterApiTest`.
- Handoff: removing a projection in the operations guide, with the rule of decision 2 and its one transaction (on
  PostgreSQL within the 30-second socket time-out, on SQLite holding the only writer; one that times out removes
  nothing and answers `503`); the route in the route table
  of `docs/guide/http.md`, the command in the "Control" row of `docs/guide/app.md`'s command table. In code, the builder gives
  `no-such-projection`'s rustdoc both meanings (not declared on this node for a read, nothing stored for a delete), as
  `NO_SUCH_TYPE`'s has, and adds the route to the table in `crates/cicada-axum/src/lib.rs`.

## Design review

Round 1 (`projection-remove.design.1`, not yet): B1 `200` with the count, the core's method and result, the `409`
check in the core; B2 another node that declares it rebuilds at its next scan, and a late completion is accepted;
B3 a bad name is `404`. Notes taken: the cost of a record of declaring nodes, the spec's titles and capabilities,
out of scope, ADR 0102's consequence, the route table. Q1 decided in the loop: `GET /projections` lists only declared
projections; leftovers are out of scope. Round 2 (`projection-remove.design.2`, not yet): B1 the problem types. Notes
taken: a writer after the removal, a bad name as `Absent` in the core, the deadlock left to the re-run, the late
completion in ADR 0102's "Not promised" and in a scenario, the command table. Round 3
(`projection-remove.design.3`, ready for tasks): notes taken: a scan across the removal, a stopped runner, one name
`Absent`, the problem type's meanings, the route in ADR 0102 and the router's table, the one transaction.

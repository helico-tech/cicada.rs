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
   included.

2. **Who may still declare it** (to decide). The store does not record which nodes declare a projection, and a record
   would need a heartbeat to forget a node that is gone. So the route refuses only while the serving node declares
   the name (`409`, as `cicada delete type` while actors exist); another node that still declares it builds it again
   from its first scan, which costs a rebuild and loses nothing. The guide says: remove a projection after every node
   runs without it. Not taken: a table of declaring nodes (a schema change and a heartbeat for one operator command).

3. **The route and the command.** `DELETE /projections/{name}` on the full router, scope `operator`: `204`, `404` when
   no version exists, `409` while this node declares it, `400` for a name the bounds refuse. `ActorClient::
   remove_projection(name)` and `cicada delete projection <name>`, which prints the count of versions removed. The
   read-only router has no delete. `docs/openapi.json` and `docs/reference/cli.md` are regenerated.

## Breakage

- Nothing breaks: a backend operation, a route, a client method and a command, all new. No E2E step: the sample
  service declares no projection; the batch gate's class for the HTTP crates is `ClusterApiTest`.
- Handoff: removing a projection in the operations guide, with the rule of decision 2.

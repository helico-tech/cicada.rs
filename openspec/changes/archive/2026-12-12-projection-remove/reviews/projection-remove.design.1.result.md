Verdict: not yet

## Blocking

B1. design.md decision 3 answers `204`, but the command prints the count of versions (decision 3, spec scenario 1) and goes through the route. A 204 has no body. Fix: `200 {"versions": n}`, as `POST .../mailbox/purge` answers `{purged}`. Also name the core method and its result (`ActorSystem::remove_projection` -> `RemoveProjectionResult`, like `RemoveTypeResult`). Put the 409 check in the core.

B2. Decision 2's accepted path has no scenario. A node that still declares the projection is already running, so it rebuilds at its next 60 s scan, not its "first". It completes again only if the runner reads completion from the store each scan. app-projections decision 2 does not say so; kept in memory, reads stay `complete: false`. Also, a `complete_projection` just after the removal re-inserts the version as complete with no rows (projection-store decision 5). Fix: the runner reads `projection_versions` each scan. Add a scenario "removed while another node declares it". State the late completion as accepted.

B3. The `400` for a bad name has no scenario. Simpler: `404`, as `DELETE /types/{name}` answers.

## Notes

1. Decision 2's reason is wrong: the node table already has a heartbeat (`heartbeat_node`, `last_seen`) and `hosted`. The real cost: a column and a check-then-delete race. The choice can stay.
2. The spec title "no node declares" promises more than the check. The route fits `projections-http`.
3. The proposal has no Out of scope section (config.yaml).
4. ADR 0102 and projection-store's "Not done" still name `projection-api`. The handoff should name `docs/guide/http.md`'s route table. `.openspec.yaml` is missing.

## Question

Q1. `GET /projections` lists only declared projections, so an operator cannot find leftovers. List them? My pick: no, name it out of scope.

## Not checked

No build or tests. PostgreSQL row locks between a removal and an actor delete. Of sandbox-door, only its proposal (no shared crate).

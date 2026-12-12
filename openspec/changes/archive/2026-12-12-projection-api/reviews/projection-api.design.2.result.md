Verdict: not yet

## Blocking

B1. **Filters when the served version is not the node's.** Decisions 1, 2, 4; ADR 0102 ("reads are the serving
node's view"). Reads serve the highest complete version, any node's (`app-projections` decision 5),
but the filter check, `/schema` and the 404 use the node's own declaration. In a rolling upgrade that adds a filter, a
new node accepts `filter=owner=x` and answers an empty version-1 page with `complete: true`. An old node answers 400
for a filter the served version 2 has. Fix: state that filters and schema are the node's and rows the served
version's, so a client compares the page's `version` with `/schema`'s. Correct the ADR sentence and add a scenario.

B2. **Two error paths without a scenario:** a cursor whose version is no longer read (decision 2), which every
completion causes for a client between pages and for `get rows --all`; and the 404 for an undeclared name. I would
give the stale cursor its own problem type, so a screen knows to restart at page one.

## Notes

1. The Why argues for the hints, now `projection-changes`. Rewrite it for rows over HTTP.
2. Decision 2 still says "to decide 1/2/3" for decided points.
3. `app-projections` decision 1 still refuses the filter names `limit`, `cursor` and `order` for this query. With
   `filter=` that can go.
4. Unnamed wire details: the body of `GET /projections`; the 404's problem type (each 404 has one;
   `no-such-projection` also sets an old server apart); the client's return on 404.
5. `system.projection(name)` is new public core API. Name its type and methods, and list it under Breakage.

## Questions for the owner

None.

## Not checked

No build or tests. `openspec validate --strict` passes. I did not read round 1's report or the HTTP guide's table.

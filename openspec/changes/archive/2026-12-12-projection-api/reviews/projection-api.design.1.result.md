Verdict: not yet

Blocking
1. Hints point at rows nobody reads (D2, spec "A change after the write"). The runner writes its own `VERSION`; reads serve the highest complete one (app-projections D5). While v2 builds beside v1, each `Replaced` sends `changed` (one per actor), yet the read shows nothing new. Send `changed` only when the runner's version is the one reads serve, and `resync` at completion. Add a scenario.
2. A stream with no runner is undefined: an unstarted system, the 5 s `serve` drain after a stop, a superseded runner. Decide what a new request gets (an empty ended 200, or 503). Add scenarios, including a stop ending streams (`/changes` stays open).
3. Contradiction: D3 says app-projections bounds `Row` by `JsonSchema` and refuses the filters `limit`, `cursor` and `order`. Its design has neither; released first, both break hosts. Add them to its D1.
4. No ADR for the new wire format; config.yaml requires one (see 0033, 0035). Extend the proposed 0102. Name architecture.md's HTTP contract in the handoff.
5. Size: two behaviours, four crates, about 7 tasks. Split off `projection-changes` (hints, SSE, client stream), with points 1 and 2.

Notes
- The proposal is stale: the `ROWS` column, and a JSON example without `version`, `complete`, `ord`. ADR 0102 and projection-store still give removal to `projection-api`.
- Say that status and hints are the serving node's.
- `/schema` is this node's `Row`, but the rows may be another version's. Return its version.
- `get rows`: other listings use `--all` and print no cursor; columns unnamed.
- `filter=name=value` (like `label=`) reserves no names. Name the 400s for a bad `order` or `cursor`.

Questions for the owner
- During a rolling upgrade, may pages show older rows with no hints until the new version completes?

Not checked
- Builds, tests, aide with dynamic query names, the guides, the client's SSE parser.

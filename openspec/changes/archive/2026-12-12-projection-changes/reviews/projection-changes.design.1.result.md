Verdict: not yet

Blocking

B1. First build, two readings. Decision 2 sends `changed` only while the runner's version is the highest complete; the spec says after rows "in the version reads serve" changed, and with none complete reads serve the node's own version (app-projections decision 5). Decide, with a scenario. My pick: send `changed` then.

B2. The end of a stream. The requirement says `resync` first; "No runner" says it ends at once: does the empty answer hold `resync`? And a runner stopped by `Superseded` ends its streams without `resync`, though reads there now serve the newer version; reconnects get the empty answer, so the page shows deleted rows until that node is replaced. My pick: `resync` before ending on `Superseded`, an empty answer without events; add scenarios.

B3. A lost hint without `resync`. A store error ends a scan or a hint's handling (app-projections decision 4); if another node wrote that actor meanwhile, the next scan finds nothing behind and this node never hints. Add "after the scan that follows a store error" to decision 2, with a scenario.

B4. `TestActors` runs no runner (app-projections decision 7), so `changes()` ends at once there and no virtual-time test sees a hint. Decide: `run_until_idle`'s scans publish to the hub, or tests use a started system.

Notes

1. A 404 for an undeclared name stops `EventSource` like a 503 (a rolling deploy adding a projection). Handoff: reopen a closed stream after a delay.
2. ADR 0102 names the stream already (ae4b1829); say what is left.
3. Name the client's item type (`Change` parses `address`); rustdoc: wait before reconnecting after an empty stream.
4. Scenario: another node completes this version; `resync` within 60 s.
5. Handoff: debounce rereads.

Questions for the owner: none.

Not checked: no build or tests; PostgreSQL listener behaviour.

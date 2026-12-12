Verdict: not yet

## Blocking

1. **Old nodes spin.** design.md D3 filters `claim_due` by hash, not `next_due_at`: an old node with a due backlog of a replaced type sleeps 1 ms (MIN_SLEEP) and claims again. store-backends forbids this for foreign pins. Pass `next_due_at` the same map; MODIFY that requirement, add a scenario.
2. **Half a start.** Types register one call at a time (system.rs:586, worker.rs:369). Replace X, conflict on Y: the start fails, X stays replaced, nobody runs X, going back is refused. Decide; add a scenario.
3. **Racing replaces.** PostgreSQL `register_in` reads, then writes (READ COMMITTED): v3 and v2 together can end at v2. Make the replace conditional on the numbers; add a scenario beside "Concurrent first registrations".
4. **Stale specs.** type-registry "A client registers a type over HTTP" (no other fields; 409 for any other contract), "The typed client and OpenAPI…" and turn-leases "Contract replacement between requests" contradict the change. MODIFY them.
5. **No error path** for `VERSION = 0`, or a `PUT` version of 0 or beyond PostgreSQL `integer`.

## Notes

- D3 "no turn starts on an older node after the replace": a PostgreSQL join reads the statement's snapshot; only the locked actors row is rechecked. Lock the type row (`FOR SHARE`, a hot row) or promise less.
- Crates misses cicada-conformance (`TypeView` literals, server.rs:390/413; its `PUT /types` drops versions).
- How `FlowActor` sets a base version is undecided; type-version-snapshots lists no core crate.
- The table is `actor_types`. Handoff misses the S8 row of docs/guarantees.md.
- Client: omit default versions, so it still works against 0.33 servers.

## Questions

- Q1: flow-keep raises every flow's version. In the same release, the first 0.34 deploy raises versions while 0.33 nodes, which check no hash, still claim. Release this before flow-keep lands? My pick: yes.

## Not checked

No build or tests run; PostgreSQL locking reasoned, not tried.

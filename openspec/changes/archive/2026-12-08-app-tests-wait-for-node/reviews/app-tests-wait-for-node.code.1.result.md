Verdict: pass

## Blocking findings

None.

## Checked

- Tasks: all three ticked, and the work is in the diff. `listed_nodes(client, count)` in
  `crates/cicada-app/tests/app.rs:39-43` waits with the shared `eventually` (10 s limit) until at least `count` rows
  exist. It is used by the two tests the proposal names, and by
  `a_worker_handles_what_a_serving_node_that_hosts_nothing_accepts`, which waits for 2 rows (worker and server).
  No change outside `tests/`.
- Cause is real: `ActorSystem::start` (`crates/cicada/src/runtime/system.rs:641-657`) writes the node row from a
  spawned heartbeat task. So `serve` can print `Listening on` before the row exists. The heartbeat writes `hosted`
  in the same call, so the `hosted.len()` check in the third test cannot see a half-written row.
- The assertions are no weaker: `>= count` is followed by `assert_eq!(nodes.len(), 1)`, which still catches an
  extra row. Every test uses a fresh `TempDb`.
- The other `nodes()` read in `app.rs` (line 481) runs after the command ended and expects no rows. It is not a
  read right after a start, so leaving it alone is correct.
- Scope: tests only, so it fits the fast lane. Version none, no CHANGELOG line, as `tasks.md` says.
- Docs: no protected file in the diff. `docs-handoff.md` is present and true: no user prose, Blocking none, and the
  20-of-20 run under load is recorded.

## Notes

1. `listed_nodes` calls `nodes()` twice, once in the wait and once for the result. That is harmless; it could keep
   the list from the last poll instead. Style only.
2. `crates/cicada-app/tests/cli.rs:437` (`nodes_types_and_health`) has the same pattern: it reads `get nodes` right
   after `system.start()`. It uses the memory store on a current-thread runtime, and the heartbeat task runs before
   the HTTP round trip ends, so the risk is low. It is outside this change's scope (`app.rs`). Not a finding.

## Not checked

I ran no tests, as the brief says. I did not re-run the load test. I did not check the PostgreSQL variants or E2E.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

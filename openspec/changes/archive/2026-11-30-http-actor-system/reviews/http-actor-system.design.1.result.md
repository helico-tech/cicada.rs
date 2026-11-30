Verdict: not yet

## Blocking

1. **A worker that stops by itself during a hook** (Decision 6; the app spec's first requirement). It covers only the task phase. Over HTTP a `Worker` stops by itself on a `Fatal` error (`worker_http.rs::a_worker_whose_leases_are_refused_later_fails_by_itself`). A hook that is waiting or retrying then keeps the process alive with no worker. Race `worker.stopped()` against each hook, as `stop.wait()` is raced now, and exit 1. Add a scenario and a test for that, and one for the worker stopping during tasks.
2. **The E2E check "one entry by `boot-worker`" can fail at random** (Tests; the sample-execution scenario). The executor runs for the whole class and also hosts `e2e.counter`, so it may lease the step. Stop it first, or assert one `seq` 1 entry from any node.

## Notes

- `cicada.dead-letters/_` and its `*` watch may already exist, because `server-token-scopes` has the executor host dead letters and set a watch. Only the counter proves the hook ran. Run this step after the checks that expect exactly two types and no watch.
- `fixtures/status.json` covers "the operations" a worker over HTTP calls. It now lacks create, send and watch (409 `Invalid`, 404 split by type). Extend it, or say why not (ADR 0047).
- ADR 0088 says "as the turn source does", but the turn source treats 409 as `Fatal`. The producing change, not the docs session, updates the status lines of ADR 0042 and 0064.
- On store nodes with random ids, each restart adds a `started-<id>` actor. "No application retry policy" has two readings now that sends keep three attempts.
- REMOVED + ADDED only renames a requirement; MODIFIED is simpler. `Step` also has a `hold_millis` field.

## Questions for the owner

None.

## Not checked

Nothing built or run; `openspec validate` not run.

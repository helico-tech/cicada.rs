Verdict: fix needed

## Blocking

1. `crates/cicada/src/runtime/system.rs`, `lease_turns` (about line 927): `self.record_worker(owner, &hosted).await` runs after `lease_batch` has called `batch.take()`. From then on the claims are no longer in the `ClaimBatch` guard. If the future is dropped during the write, the claims are neither handed out nor released. A client that disconnects while `POST /leases` is in flight drops the handler future, because the axum handler awaits `lease_turns` directly. Its messages then stay leased for a whole TTL. Before this change no await came between `take()` and the return. The rustdoc of `lease_turns` still promises: "Claims are guarded until they are returned: when the future is dropped ... every claim not handed out gets one release attempt". How to see it: give `record_worker` a `Faults` that sleeps, drop a `lease_turns` future with `tokio::time::timeout` during that sleep, let background work settle, and the message cannot be claimed again until the TTL expires. Fixed looks like this: a `lease_turns` future dropped during the record releases its claims, with a test for it. Either spawn the write after the synchronous reservation (no added latency, safe when dropped), or await it while the claims are still in the batch, before `take()`.

## Notes

1. The same await also delays the response by one store write after the admission check. A slow store hands out leases with less time left. Spawning the write fixes this too.
2. Comment lines over 120 columns: the `lease_turns` rustdoc (129), the module doc of `postgres/schema.rs` (131) and the first conformance case's doc (123). The line edited in `e2e/README.md` is also no longer wrapped.
3. The docs handoff writes `ActorSystem::workers() -> Vec<WorkerInfo>`. It returns `Result<Vec<WorkerInfo>, OpError>`.

## Not checked

I ran no tests or builds and did not prove finding 1 with a test. I did not compare `docs/openapi.json` field by field. I did not check whether the E2E class or the PostgreSQL runs passed beyond what the builder reports.

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28

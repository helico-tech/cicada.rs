Verdict: not yet

## Blocking

B1. A delete during a rebuild sends nothing (design decision 2; spec "A deleted source"). The design sends `changed` for a gone source only while its own version is served. But a delete drops the actor's rows from every version (projection-store decision 2), the served older one too. The spec's scenario has no condition, so the two disagree. Fix: a gone source sends `changed` in every state. A delete and create in one commit drops them too: send, or name it.

B2. The served version can change without a `resync` (decision 2). `resync` comes only when the runner's own version completes. Missed: another node completes a lower version during a first build (VERSION raised in a rolling deploy before v1 finished), and `projection-remove`. Reads switch rows with no `resync`, and in the first case `changed` is sent for unserved writes until the next scan. Fix: a scan that finds a different served version or completeness than the last scan sends `resync`. Add a scenario.

## Notes

1. `TestActors` has no hints, so a deleted source sends nothing in tests. Say so, or publish it.
2. Client: is the item a new `cicada_client::ProjectionChange`? The core's `#[non_exhaustive]` variant cannot be built in the client. Is `no-such-projection` `ClientError::Api`, or `None` as `rows` answers?
3. Spec: there is no 404 scenario (problem+json, before any stream). It does not say whose "completion".
4. Not named: the route table and the "Change hints" paragraph in `crates/cicada-axum/src/lib.rs`. Proposal Impact says ADR 0102 changes; the design says it does not.
5. An unstarted host or a stopped node answers empty 200s forever, and browsers reconnect every few seconds. Add this to the handoff.

## Questions

None.

## Not checked

Runner and hub are unbuilt (checked against their designs). No tests run.

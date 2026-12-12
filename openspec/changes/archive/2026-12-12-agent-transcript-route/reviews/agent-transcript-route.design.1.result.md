Verdict: not yet

## Blocking

B1. Error paths without an answer or scenario (design 3, spec). (a) The run lookup can fail (store `Unavailable`); `agent-transcripts`' `None` covers only absent. A 5xx makes `EventSource` give up for good, as `projection-changes` decision 3 says. Pick: 200 with the error event. (b) The key segment: decoded as on `/actors/{type}/{key}` (ADR 0021)? Malformed: 400 or 404? (c) A `Last-Event-ID` that is not a number. Add scenarios, and one for `from`'s 400.

B2. Decision 2, still "(to decide)" though the proposal says decided. "token_check off and loopback" contradicts ADR 0090: loopback is reachable by DNS rebinding, which reads a GET. It also allows a bare route under `host_auth`, whose API is guarded. And `EventSource` sends no `Authorization` header, so the host's layer must accept a cookie, or the page uses `fetch`. Pick: the rustdoc says the router has no auth, so merge it under a layer a browser passes; drop the loopback clause.

## Notes

1. Nothing builds or tests feature `http`: no member enables it, so `cargo test --workspace` and clippy skip it. Simpler: no feature; else enable it in `examples` and `feature-builds.sh`.
2. `event: error` collides with `EventSource`'s own `error`; rename it, e.g. `failed`.
3. Say the router shares `transcript`'s 32 follows and `archiver`'s interval, in either call order.
4. `KEEP_ALIVE` is `pub(crate)` in `cicada-axum`: say the route repeats the 15 s comment and `X-Accel-Buffering: no`.
5. Handoff: the live path needs the browser on the `serve` node running the container; with placement on `worker` nodes, about two intervals.

## Questions

Q1. Factory merges its dashboard on loopback with `App::tokens` on and no auth; decision 2 and B2's pick both forbid the router there. Accept (pick: Factory adds auth or calls `transcript` itself), or allow loopback?

## Not checked

The reader's signature (unbuilt); browser reconnect timing.

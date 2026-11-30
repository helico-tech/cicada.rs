Verdict: not yet

Blocking
1. W6 and W11 claim more than the Rust worker does (ADR 0089, Decision). `keep_lease` (executor.rs) retries every failed renewal after `min(heartbeat/4, 1 s)`: `Invalid`, `Fatal` (so `401`/`403`), a malformed success and an unusable TTL included, until the deadline or `LeaseLost`. The architecture says the same ("Failed renewals are retried"). Limit W6 to completion (plus a lease call, which stops the worker). Have W2/W11 say that a failed renewal of any kind is retried until the deadline.
2. The conformance app's watch cannot work (design Decision 3/4). `b` watching `a` needs `Failed` and `Stopped` with the exact cicada schemas in `conformance.probe`'s contract (`watch::watcher_problem`; architecture glossary "Watcher"), or the watch is refused. Add both messages and what the handler does with them. Decision 5 then checks six message names, not four.
3. A release will fail (design Decision 6). `scripts/gate.py` `archives()` hardcodes four fixture names for the release check, and `test_gate_release.py` does too. Name both. The packager has no per-tag set like `skill_members`, so "an old tag still packs" is not true as written: make the set per commit, or drop that claim.
4. W1 says "has stopped by the deadline". Rust aborts *work* when the deadline passes. The abort takes effect at the handler's next `.await`, and a handler that blocks runs on (`STUCK_AFTER` only logs a warning). That clashes with the proposal's "no behaviour change". Either reword W1 to match the code (cancel at the deadline, discard the effects, start no completion), or state that the Rust worker does not meet W1 for handlers that block.

Notes
- W5: the architecture also makes a `Rejected` that carries a retryable or invalid failure a protocol error, and the code does too. Add it.
- W2/W3: on a cancel request the worker completes `Cancelled`; it does not release. Say so.
- W7 (no redirects, a time limit on each call) holds for `cicada worker --server`, not for `ActorClient::new`. Name the reference worker.
- `Fail`: say whether it is retryable.
- Docs handoff: `docs/guide/http.md` ("The four files" and its table) and `docs/how-to/releasing.md:123` ("four fixed").

Owner question
- Q1 (W1): describe Rust as it is, or keep strict and accept that Rust does not conform for handlers that block? My pick: describe Rust.

Not checked: ADR 0088/W12 against the code of `HttpActorApi`; W8 against every case in leases.json.

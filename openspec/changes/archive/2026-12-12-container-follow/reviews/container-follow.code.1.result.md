Verdict: pass

## Blocking findings

None. All 5 tasks are ticked and their work is in the diff. Every scenario has a test: the fake's tests, the `logs.rs` cursor test, the older-runtime test, and the 3 new E2E steps plus the driver-`none` follow. Version 0.35.0 is everywhere, the changelog and openapi are updated, and no protected docs are touched. The handoff is true to the code. The three departures fit decision 3: the read is lazy, so a 404 or 409 after the call is a removal during the follow.

## Notes

1. `docker/mod.rs` `follow_logs`: the `unfold` stream panics if it is polled after `None` (futures-util 0.3.34). The fake keeps giving `None`, and its test asserts that. The `Stream` contract allows this, but `.fuse()` would make both runtimes agree.
2. `logs.rs` `Counter`: `per_second` keeps one entry for every second with output, for the whole follow, so it grows over a long follow. Pruning seconds well behind the newest would bound it.
3. `error.rs`: the rustdoc of `ErrorKind::Conflict` and `Unsupported` lists the calls that give each kind. Neither list names `follow_logs`.
4. `fake.rs` `fail_follows`: the doc says "every open follow". It skips an ended container's follow that still holds unread lines (`!follow.ended`).
5. Handoff section 1: it does not cover an `inspect` after the end that still says `Created`. A follower that calls again at once spins, because each call ends at once. Suggest waiting until it runs.

## Not checked

I ran no tests, builds or E2E; I relied on the builder's report. I did not re-test Docker's own behaviour against a daemon (a created container's read ending, a 404 or 409 at the read). I checked bollard 0.21.1 and tokio from source: the timeout covers only the response headers, and `Duration::MAX` gives no deadline.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

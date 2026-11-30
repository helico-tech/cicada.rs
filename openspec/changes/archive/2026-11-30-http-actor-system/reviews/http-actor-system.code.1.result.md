Verdict: fix needed

Reviewed `a64edef3..25068618` only (the stacked siblings are reviewed elsewhere).

## Blocking

1. `sample-service/tests/sample_service.rs:646-659`: the second run proves nothing, so the scenario "a restart with the same worker id sends the step as a duplicate" (sample-execution) has no real test. In run 2, every `eventually` and assertion is already true from run 1: count 1, message `Done`, dead letters, watch. `worker.stop()` is sent at once, and a stop while the worker waits for the server or runs the hook still exits 0. Run 2's hook may never send. A hook that used a random id would pass too. To see it: nothing in the loop waits for anything that run 2 alone produces. Fixed means run 2 waits for a sign that its own hook finished before the stop, then asserts (1, 1). Examples of a sign: its "Sample node boot-worker: hosting …" log line through a captured subscriber, or a request count on the server.

## Notes

1. The builder's point on three types is right. `server-token-scopes` made the first executor step expect `cicada.dead-letters`, `e2e.counter` and `e2e.slow`. The new step runs after that "no bootstrap, no watch" check, which is what matters. The design's "exactly two types" (and task 4's "two types") is stale wording.
2. The builder's `ApiOf` closure is fine. It is `pub(crate)`. The closure and the source come from one client. `HttpActorApi::new(client, &worker)` still takes the id and types from the worker (decision 1), and the fake-source unit tests keep working. Passing a separate `ActorClient` would add a second source of truth.
3. `actor_api.rs:37,47`: "a redirect is Fatal" holds only for a client without redirects. The example uses `ActorClient::new`, which follows redirects, and too many redirects become `Unavailable`. Say so as `turns.rs` does, and use a no-redirect client in the example and in handoff §3.
4. `sample_service.rs:676`: the "the hook ran" check finds the server's dead letters, not the direct-store worker's. The worker's part rests on a 300 ms sleep. `serve` covers the scenario.
5. `worker_http.rs`: the hook test runs without `require`, so only E2E proves that the hook's create, send and watch carry the token, and nothing proves they carry the context header. Setting `require` in that test would cover both.

## Not checked

I ran no tests (the builder reports fmt, clippy, crate tests, fixtures, the E2E class and openspec validate). I did not check the hook/turn race under load or the Docker image contents.

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28

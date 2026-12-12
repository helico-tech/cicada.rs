Verdict: pass

## Blocking findings

None. All 5 tasks are ticked and their work is in the diff. Each of the 19 scenarios has a test in `tests/door.rs`, and
the cost and decimal rules have unit tests in `door/usage.rs` and `door/count.rs`. Versions are 0.36.3. No protected
docs are touched, and the CHANGELOG has its entry.

## Notes

1. Handoff item 3 (SIGTERM bullet), the CHANGELOG and the doc of `serve` (server.rs:245) say a request that "comes"
   after SIGTERM answers 503. But the listener closes and hyper closes idle keep-alive connections, so a new request
   gets a connection error; `sigterm_waits_for_the_response_under_way_and_exits_0` asserts this. Better: "stops
   accepting; a request that waits for a place answers 503".
2. Handoff item 3 says a blind cut costs "about $10" (1M window, `max_tokens` 128,000). At the tests' Opus rates it is
   1M x $10/M + 128k x $25/M = $13.20. Give the formula or the real figure.
3. `requests` is counted when an exchange ends. So a request still connecting after the 5 seconds counts as sent and
   is charged a full cut. This is conservative and disclosed; a clause in the handoff would do.
4. Fixed 200-300 ms sleeps let a 9th request reach `take_place`. Most tests fail safe, but
   `sigterm_answers_503_...` panics in `open().unwrap()` if the 9th is not yet accepted when the listener closes.
5. `write_changes` does blocking `std::fs` writes on a runtime worker. It is harmless for this small file, but
   `spawn_blocking` would keep the writes off the worker.

## Not checked

I ran no build or test. The builder did not run `cargo test --workspace` or the E2E `AgentRunDockerTest`. I did not
prove by experiment how hyper detects a hang-up before the headers; the passing tests cover it. I checked the exact
float parsing of decimals by reasoning only.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

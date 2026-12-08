Verdict: pass

Reviewer: claude-opus-5-5 (same family as the builder; owner: no GPT, 2026-11-28).

## Blocking findings

None.

All four tasks are ticked and their work is in the diff. Each of the five spec scenarios has a test in `crates/cicada-client/tests/client.rs`: the wanted value; a missing actor and one deleted mid-wait; 408/429/502/503/504 plus a broken body, then the state; Body, 500 and an ftp base URL each end after one read or none; a zero `every` sends no request. The refactors keep the old behaviour: the `!is_builder()` checks are flipped into `unavailable_transport`, the 408..504 guard comes after the 400-range arms in `kind()` and `unexpected()`, and `state`/`get_actor` are moved into `actor_view`/`decode_state` unchanged. The version is 0.32.0 in Cargo.toml, Cargo.lock, both SKILL.md files, plugin.json and openapi.json. CHANGELOG has an entry. No protected docs are edited. The handoff matches the code (signature, retry set, `None`, test names). Its example uses real APIs: `FlowRun::key`, `ActorRef for FlowRun`, `FlowState::status`, `outcome(&ActorAddress)`. It says it is not compiled.

## Notes

1. CHANGELOG.md (0.32.0 entry): "the retries of a send share one crate-private rule for what is unavailable". Sends share only the transport half. Among statuses they still retry only 503. Suggested wording: "share its transport half".
2. lib.rs `unavailable_status` doc says it is "The one 'unavailable' rule of the crate", but the send loop still compares with `SERVICE_UNAVAILABLE` itself. Name that exception, or the next reader will think sends retry 502/504.
3. `wait_state_asks_again_while_the_node_is_unavailable_and_stops_at_any_other_error` checks three scenarios in one test. When it fails, the test name says less about which one broke. Style only.
4. The handoff leaves "Done only" against "any end" to the docs session ("Pick one"). That is fine, but the docs session should say which one it took.

## Not checked

I ran no tests, clippy, fmt or doc builds; I relied on the builder's report. I did not compile the handoff's example. I did not look into the cicada-app `node_config_for_…` failure the builder saw once. I did not check gate evidence.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

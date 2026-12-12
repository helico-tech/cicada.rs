Verdict: fix needed

## Blocking

1. `crates/cicada-sandbox/src/runner.rs:387` (`proxy_env`). The two variables are joined each with only its own image value. An image that sets only `NO_PROXY=localhost` gets `no_proxy=door`. curl, Python and Node's undici read the lowercase name first, so for them the image's list is gone. The spec says "keeping an image's own value", and this does not.
   How to see it, as checked here: with `http_proxy=http://127.0.0.1:9 NO_PROXY=localhost`, `curl http://localhost:1/` connects to localhost directly. With the runner's `NO_PROXY=localhost,door no_proxy=door` added, it connects to the proxy. Python's `proxy_bypass_environment("localhost")` gives `False` (its `no` is `door`). In a run, the agent's calls to its own local servers then go to the door, which refuses them (`egressPlainHttp`).
   Fixed means: both variables get the same value, which is the image's `NO_PROXY` and `no_proxy` entries (duplicates removed) followed by the door's host. `tests/runner.rs:1171` then expects `no_proxy=localhost,.internal,127.0.0.1`. The handoff gets a matching line, plus a caveat that loopback is proxied unless the image's `NO_PROXY` lists it.

## Notes

1. Even with that fix, an image without its own `NO_PROXY` sends `localhost` traffic to the door. curl, Python and undici do not skip loopback by default (Go does). Consider adding `localhost,127.0.0.1,::1` in a later proposal.
2. `usage.rs:191`: the renamed test no longer shows that an unknown field in `usage.json` (from a newer door) is still read. Keep one unknown top-level field in the test.
3. `door.rs:99` is 147 columns long; re-wrap it.
4. The `AgentRun` docs (`run.rs:477`) still say only that the door's usage goes into `RunEnd::llm`, and the `door` step does not mention the profile's hosts. Name `egress` in both.
5. `e2e/README.md` does not cover the new step, and the fake-claude build now also needs Debian's apt mirror. The handoff does not route either one. Also, Node's `fetch` ignores `HTTPS_PROXY` unless `NODE_USE_ENV_PROXY=1` is set, which would make a useful caveat in the agents guide.

The "also check" item is done: both usage checks print the door actor's phase, errors, end and pending end.

## Not checked

I ran no suite or E2E; I relied on the builder's report. I did not re-run the recording. I did not test behaviour with IPv6 door authorities.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

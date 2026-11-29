Verdict: pass

Reviewed commits 5f0b5502..f7e77a22 (base 7a7af734) of feat/answer-keeps-request-headers, read from git. Reviewer of the same family (claude-opus-5-5): the owner allows no GPT reviewers since 2026-11-28.

## Blocking findings

None.

## Checked

- Tasks 1-6 are ticked and their work is in the diff: `headers.rs` (kept/check/step_options with unit tests), permits, placement (Notify and TellGone), job graph (Dispatch, SendCancel, Report, and an outside Report sent directly with step_options), the `CopyHeaders` rustdoc, the regenerated contracts, CHANGELOG, version 0.28.0 in Cargo.toml, both skills, plugin.json and openapi.json.
- Every spec scenario has a test: permits (4 scenarios plus a repeated Acquire, an audit check and a refused create), placement (2 scenarios plus old state and the bound), job graph (3 scenarios plus a refused create).
- No other self-send in the three actors still takes the triggering turn's correlation id for an answer. A repeated Acquire or Ask keeps the first one's headers.
- The only protected docs in the diff are generated (contracts, openapi.json). The handoff matches the code.

## Notes

1. Landing: `git merge-tree main 06a3e040` conflicts in CHANGELOG.md, because main has since dated 0.27.1 (cf818060). The conflict is easy to resolve, but it has to be resolved by hand.
2. `placement.rs:1256` calls `headers::kept` before `ask()`, so a repeated Ask or a refused one can still log the "not kept" warn line for headers it then throws away. This is harmless, but the log is noisy.
3. A pool or run whose state predates the change now sends its step messages with no correlation id, where before they took the triggering turn's. The spec's old-state scenario only talks about headers. This matters little, since the maintenance window drops old state anyway.
4. `JobGraphState.headers` and `correlation_id` lack `#[serde(default)]` on the public struct. Decoding goes through `RawState`, so this is fine as long as that stays true.

## Not checked

I ran no tests or builds: no targeted test, no clippy, no fmt. I relied on the builder's recorded checks. I did not check the OTel path (that cicada-otel sets fresh trace context on the step send) beyond the design's claim and the CopyHeaders-based trace test.

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28

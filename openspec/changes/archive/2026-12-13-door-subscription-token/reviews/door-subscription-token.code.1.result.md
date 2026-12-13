Verdict: pass

## Blocking

None. Each task's work is in the diff, every scenario has a test, and the checks named in the brief hold:
- The secret goes only into the door's secret files (`door.rs` `door_files`). `upstream_request` builds a new header map from `REQUEST_HEADERS` (no `authorization`, no `x-api-key`), so a client's `Authorization` never passes on. The door's `Debug` and its key errors name only the path.
- With `oauthToken`: `Authorization: Bearer`, no `x-api-key`, and `oauth-2025-04-20` once (the betas are deduplicated in `check_headers`, and the beta is added only if missing).
- With a key: same headers as before, and the betas rule is unchanged (`oauth && …`). The existing test asserts no `authorization`.
- A door file that names `keyKind` without the LLM part is refused. An old door file reads as `apiKey` (`Option`, `kind_of_key`), and so does an old `ResolvedLlm` (`#[serde(default)]`).
- ADR 0107 matches the code, apart from note 3.

## Notes

1. `crates/cicada-agents/src/run.rs:53-55`: the `AGENTS_VERSION` rustdoc says an older node "cannot read … a resolved run with `keyKind`". But `ResolvedLlm` has no `deny_unknown_fields`, so an older node reads the run and silently drops the kind. Its door would then send the token as `x-api-key` and get 401. The version raise still keeps such runs off older nodes; only the wording is wrong ("would drop `keyKind`").
2. `crates/cicada-agents/tests/llm.rs` `the_kind_of_key_reaches_the_run` sets `keyKind: "apiKey"` before it reads `saved` back. So no test reads a stored `ResolvedLlm` that lacks the field. Also read `saved` before adding the field.
3. ADR 0107's Decision says the door "checks … as for a key". With `oauthToken` it also lets `oauth-2025-04-20` through even when `betas` does not list it (design, decision 2). One clause would make the ADR match.
4. Two added rustdoc lines are over 120 columns:
   - `llm.rs`, the `ResolvedLlm` doc ("kind, the egress network, …").
   - `door/mod.rs`, the `DoorFile` doc ("`keyKind`, `serverTools` and `betas` only with them…").
   The first line also appears in both contract snapshots, so record them again after rewrapping.

## Not checked

I ran no tests (the builder's evidence stands) and no E2E. There was no real-API run: task 3 was skipped because no token was given, and `recording.md` says so. Of the handoff, I only checked that its anchors and the 5-minute-wait claim are true. I did not compare the proposed prose against the rest of the guide.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

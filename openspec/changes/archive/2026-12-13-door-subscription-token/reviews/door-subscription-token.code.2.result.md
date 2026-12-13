Verdict: pass

## Blocking

None. The fix commit d820fad9 (7 files, against 64d10348) takes round 1's four notes and breaks nothing:

1. `run.rs:53-56`, the `AGENTS_VERSION` rustdoc: it now says an older node would read a resolved run with `keyKind`, drop the kind, and send the token as `x-api-key` (401). The version raise keeps such runs off that node. This is true to the code: `ResolvedLlm` has no `deny_unknown_fields`.
2. `tests/llm.rs` `the_kind_of_key_reaches_the_run`: it now removes `keyKind` from a clone of `saved` and checks that the result reads as `KeyKind::ApiKey`. `KeyKind` is already imported.
3. ADR 0107's Decision now says the door lets `oauth-2025-04-20` through when a request names it, even when `betas` does not list it. This matches `rules.rs:110` (`!(oauth && name == OAUTH_BETA)`) and `server.rs:749` (the door adds the beta only when it is missing).
4. `door/mod.rs`: the `DoorFile` doc is rewrapped, and no line of the file is over 120 columns now. Both contract snapshots changed only in the `ResolvedLlm` description, and that text matches the rustdoc. No other file holds the old text.

## Notes

1. `crates/cicada-agents/src/llm.rs:381` is still 127 columns ("the agent runs, … Carried in [`Resolved::llm`](crate::Resolved::llm) and saved in"). The rewrap moved the overflow down one line instead of removing it. rustfmt does not wrap comments, so no check fails, and `run.rs` already had six doc lines over 120 at base. To fix it: move "and saved in" to the next line and record both snapshots again.
2. `run.rs:55`: "so that its door sent … and got 401" is past tense inside a "would" clause. "so that its door would send … and get 401" reads better. This is wording only.

## Not checked

I ran no tests and did not check gate evidence. I relied on the builder's report: fmt, clippy, cicada-agents 251, cicada-sandbox 256, rustdoc, docs 11 and openspec --strict. I read only the fix diff, not the rest of the change again. No E2E and no Docker.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

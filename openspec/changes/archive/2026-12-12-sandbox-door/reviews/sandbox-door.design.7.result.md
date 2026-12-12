Verdict: not yet

## Blocking

1. **Tests contradict decision 4.** `design.md`, Tests: "a `server_tool_use` and its result passing only with their prefix listed" is left from round 4. Decision 4 and the spec (round 6 B1) refuse those blocks whatever `serverTools` lists, and a later test line says so. The first builds the hole back. Change it to "refused even with their prefix listed".
2. **A message's own keys are unchecked.** Decision 4 walks each message's `content` but allow-lists nothing on the message object. The door passes `per-turn-control-2026-07-01` and `mid-conversation-tool-changes-2026-07-01`, betas named for per-turn shapes (`role: "system"` and `tool_addition` are such shapes). A per-message field that adds a tool or a source would pass. Allow-list `role` and `content` (plus what the recording shows) and refuse other keys by name, as at top level. Add a test and a spec line.

## Notes

1. Decision 3: check every `anthropic-beta` line and send one header built from the checked names (B5 for headers). Test two lines. Consider pinning `anthropic-version` to `2023-06-01`.
2. Decision 5: `contextTokens` priced "as input" is no upper bound when the request writes the cache (`ephemeral` 1.25x, 1-hour 2x). Price it at the 1-hour cache-write rate.
3. Untested error paths: a body over 32 MiB or not JSON. Unspecified: `usage.json` that cannot be written after start (log and serve, or stop?).
4. Size: two behaviours, filter and meter. Past 5 tasks, move usage, budget, places and `usage.json` into `sandbox-door-budget`, before `sandbox-door-llm`.
5. Handoff: `docs/how-to/upgrading.md` says the default feature is `cli`; it now also builds `door` (axum, reqwest, aws-lc-sys).

## Questions for the owner

None.

## Not checked

Nothing built or run; not checked: what the two 2026-07 betas allow (after my knowledge cutoff), whether the API bills non-2xx answers, the musl image build. Earlier review reports not read, on purpose.

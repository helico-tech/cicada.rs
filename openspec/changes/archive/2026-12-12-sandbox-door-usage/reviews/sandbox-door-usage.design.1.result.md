Verdict: not yet

## Blocking

B1. Fields of a `budgetExceeded` end (design.md, Decision 5; agent-run delta, "A spent budget"). "results" can be read two ways; `reason` and `changes` are not named. Dropping `reason` hides `endMismatch` (the agent wrote end.json), `container` (OOM) and `outputs`. Fix: list every field kept. My pick: only `programFailed` and `invalidOutput`, how the program reacts to the door's 403, become `budgetExceeded`; other `failed` reasons stay, with `llm.budgetExceeded` true. Keep `changes`.

B2. `LlmBudget.max` has no check or scenario (Decision 1; agent-spec delta). Nothing covers a `max` of 0 or below `default`. A spec budget of 0 parses, then hits `llm.invalid` through the door's check. Fix: the catalog refuses a `max` below `default`; a spec's 0 is `llm.budget`; MODIFY the "A bad LLM section" scenario.

## Notes

1. ADR 0097 (parts 1, 2) puts cost among the spec's `limits`, with a maximum per author group. The design puts it in the harness, capped catalog-wide, without naming this departure. Name it.
2. `doorRead`: retry store errors as `read` does (3 reads), or one passing error turns `budgetExceeded` into `failed`. Say where the "why" shows (one warning, like `doorEnd`). A `format` other than 1 is unreadable.
3. `LlmUsage` drops `serverToolRequests`, which the door counts and egress may enable. Add it now.
4. Breakage: the new field breaks hosts that build `HarnessSpec::ClaudeCode` as a literal (`tests/run.rs` does). Say whether `ResolvedLlm::new` gives a host policy the spec's budget. The agent container's snapshot changes too.
5. If 0.37.0 ships before this lands (`status.py` says "release now" while this is `described`), `AGENTS_VERSION` rises again. Decision 3 plans for that; Breakage does not.

## Questions

Q1. Budget max per author group, or catalog-wide? My pick: catalog-wide.

## Not checked

Claude Code's exit code after a 403 (assumed 1); `sandbox-door-llm`'s code. No build or tests run.

Verdict: not yet

## Blocking (each a line)

1. **SIGTERM while requests wait for a place** (design 6). May one take a place freed in the 5 seconds? Then a billed exchange starts after the stop, cut at `contextTokens` + `max_tokens`. Decide none starts (503); add a scenario.
2. **Which counter holds a cut's estimate.** The spec counts `contextTokens` "as input". Design 4 prices it at the 1-hour cache-write rate. Then tokens × rates ≠ `costNanoUsd`. Name the counter (mine: 1-hour write).
3. **Spec delta.** No scenario for the new `max_tokens` 403, a hang-up while waiting, or a later failed write. These contradict:
   - "SHALL count an answer that does not complete" vs a free SSE `error`;
   - "SHALL refuse a request" vs token counting;
   - exit 1 vs `sandbox-door`'s "SHALL exit 0 on SIGTERM" (use MODIFIED).

## Notes

1. Per Anthropic's docs, `usage.iterations` also comes from server-side compaction and fallbacks. With a compaction beta a cut misses later input, so the bound fails there too. Name it beside `serverTools`.
2. Say how USD becomes nano-dollars; round costs up ($0.0375/MTok is 37.5 per token).
3. Up to 8 tasks write `usage.json`. Use one writer: a shared temporary name races.
4. If `sandbox-door` is released first, a required `budget` breaks a released `DoorFile`. Ship both together, or name it in the handoff.
5. Size fits five tasks.

## Questions for the owner

Q1. With a 1M window, one reset before `message_start` costs about $10.56 on Opus 5.5 (1M × $8 + 128k × $20), and the worst overshoot is 8 times that. Acceptable for small budgets? My pick: yes, named in the handoff.

## Not checked

Live API docs on `message_delta` input and billing of resets; hyper dropping a waiting handler on hang-up; door code (not built); earlier rounds.

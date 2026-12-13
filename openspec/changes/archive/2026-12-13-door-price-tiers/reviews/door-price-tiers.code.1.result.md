Verdict: pass

## Blocking

None.

## Checked

- Tasks 1 to 4 ticked, each in the diff.
- `Rates::cost` (door/usage.rs) picks the step when input + 5m write + 1h write (with the unsplit write) + cache read
  is strictly above `tokens`; output alone never counts. `Ledger::spent` (mid-answer budget), `settle` (end) and
  `Counters::cut` all go through the same `cost`, so the three agree. A cut with no input counts `contextTokens` as
  1-hour writes; `check_step` forces `tokens < contextTokens`, so that is always above the step and priced at it.
  Opus cut: 1M x $8 + 128k x $20 = $10.56; Haiku: 1M x $1 + 128k x $2.50 = $1.32. Both match.
- `check_step` refuses `tokens` 0 or >= `contextTokens`, a rate below the model's own, more than 6 places, and an
  unknown field (`deny_unknown_fields`). `ResolvedLlm::check` runs `door_file(..).check()`, and `ModelPrices::price`
  carries `above`, so the catalog and `ResolvedLlm::new` refuse a bad step by the door's check.
- `above` is `serde(default, skip_serializing_if)` on both `Price` and `ModelPrices`: an old door.json and an old
  saved `ResolvedLlm` still read, and a model without a step writes no `above`.
- Every spec scenario has a test (usage.rs unit test, door.rs integration tests, llm.rs, run.rs).
- Version places at 0.40.0: Cargo.toml, Cargo.lock, openapi.json, both skills, plugin.json. AGENTS_VERSION 6. The
  door and container snapshots show `PriceStep`. CHANGELOG has `0.40.0 — unreleased` with the upgrade note.
- No protected docs touched. The handoff matches the code (the 5-minute `READY_LIMIT` too).

## Notes

1. No test shows the mid-answer budget check at the step's price (for example, a stream whose `message_start` is past
   the size and trips the budget). It holds by construction, since `spent` calls the same `cost`.
2. tests/run.rs gives `claude-sonnet-5-5` a made-up step (200k, 2x). That is fine as a fixture, but a one-line comment
   saying the prices are not real would stop someone copying them.

## Not checked

I ran no tests. I relied on the builder's report and the gate evidence. I did not run PostgreSQL, the workspace test
suite or E2E. I did not check the prices against Anthropic's page; I took them as given.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

Verdict: pass

## Blocking findings

None.

## Notes

1. `crates/cicada-sandbox/src/claude_code.rs:228`: `.sum()` over `u64` panics on overflow in a debug build (no
   release profile overrides, so release wraps). Two models near `u64::MAX` would panic the runner's parser. The
   ledger uses `fold(0, u64::saturating_add)`; the same here would match it. Not a real-world case.
2. Design decision 1 also falls back when `modelUsage` is not an object (an array or a number). The code does this,
   but no test covers it. The spec's scenarios list only absent, `null` and `{}`, so this is not a missing scenario.
   One more value in the loop of `without_model_usage_the_counts_are_the_main_loop` would cover it.
3. The CHANGELOG `Changed` entry lists only absent, `null` and `{}` for the fallback. "Or not an object" would make
   it complete.

## Checked

- Sum rule: the sum is used only for `Some(Value::Object(m))` with `!m.is_empty()`. A missing or non-`u64` field
  counts 0 (`filter_map`). Everything else falls back to `usage`. The cost is `total_cost_usd` in both branches.
- Event and end: the same `Usage` value goes to the event and `self.usage`. `result_usage` asserts that the two are
  equal in all three tests.
- The repository's recordings have `modelUsage` equal to `usage`, so `tests/claude_code.rs` holds as before.
- Door test: `spent()` charges a flight's input with `rates.cost`, which applies the step. 150,000 input tokens cost
  75,000,000 nano-dollars at the step price and 15,000,000 at the model's own price, against a budget of 50,000,000.
  Only the step price refuses the second request (403, budget 1). Without the step, the second request reaches the
  one-shot streaming upstream and the test fails. The cost is charged to Haiku (the request's model, not the
  `message_start` model).
- Tasks ticked; all three spec scenarios have tests; no protected docs in the diff; version 0.40.0 in Cargo.toml,
  both skills and plugin.json. The handoff is true to the code, and the sentence it targets is in
  `docs/guide/agents.md` lines 692-694.

## Not checked

I ran no tests, builds, clippy or E2E (as the brief says). I did not replay the `sandbox-real-run` recording.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

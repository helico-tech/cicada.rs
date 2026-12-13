# Proposal

## Why

`sandbox-real-run` found on 2026-12-13 (prices from Anthropic's pricing page that day):

- Claude Haiku 5.5 costs $0.10 input and $0.50 output for prompts up to 100K tokens, and five times that beyond. The
  door's `ModelPrices` holds one price per kind, and the catalog's rule (`llm.rs`) says to give each model its highest
  tier, so the door counts a Haiku run at five times its bill; the rustdoc example there breaks its own rule.
- `llm.rs`'s rustdoc example and the E2E's `llm_section` price Claude Opus 5.5 at $5, $25 and $0.50 (Claude Opus 5's);
  its prices are $4 input, $20 output, $5 and $8 cache writes and $0.20 cache read. The agents guide's example is the
  docs session's, handed off by `sandbox-real-run`.
- The E2E suite bounds each test at 4 minutes, shorter than a real run's `PT5M`, and `CICADA_E2E_ONLY` matches names
  by substring (`real_run_c` also runs `real_run_command`); worth a line where this change touches the suite.

## What Changes

- A model's prices in the catalog can name a prompt size past which other prices apply, and the door counts each
  answer by its own prompt's size; without one, one price as today.
- The examples' Opus 5.5 prices are corrected.

## Decided

- The shape (a second set of prices past a size), what counts as the prompt, the catalog's check and the version
  (`AGENTS_VERSION` 6, 0.40.0): design, decisions 1 to 5. The E2E suite's bound stays a note: no real run is in the
  suite.

## Order

After `door-subscription-token`.

## Impact

Crates: cicada-agents, cicada-sandbox, cicada-e2e. **BREAKING**: `AGENTS_VERSION` 6.

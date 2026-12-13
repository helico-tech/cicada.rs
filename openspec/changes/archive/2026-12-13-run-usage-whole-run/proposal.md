# Proposal

## Why

`sandbox-real-run` found on 2026-12-13 that a Claude Code run's `usage` event in its transcript, and the usage in its
`end.json`, take their token counts from the result's `usage`, which covers the main loop only, and their cost from
`total_cost_usd`, which covers the whole run (`ClaudeCodeParser::result` in `crates/cicada-sandbox/src/claude_code.rs`).
In a run with Claude Code's WebSearch, a side request, the counts said 443 output tokens and the door counted 796, at
the same cost. A host that reads the counts sees less than the run used; the door's own usage is right.

## What Changes

- The parser takes the counts of the whole run when Claude Code's result gives them (its per-model usage), and the
  result's `usage` otherwise, so the counts and the cost cover the same requests.

## Decided

- The sum of the result's per-model usage, checked against the recording first; no models in the transcript: design,
  decisions 1 to 3.

## Order

After `door-price-tiers`.

## Impact

Crates: cicada-sandbox.

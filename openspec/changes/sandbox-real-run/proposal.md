# Proposal

## Why

No run has gone through the door to the real Anthropic API: the door's tests and the E2E use fakes, and the
recording of the pinned Claude Code (`sandbox-door/recording.md`) saw no real answers. Several open points wait on
one such run (R1, agreed by the owner on 2026-12-12, after `sandbox-door-llm`): the owner gives the key.

## What Changes

- Four recorded Claude Code runs through the door against the real API, one at a time, their budgets $0.61 and a stop
  rule at $0.80 (design, decision 3), on this Mac's Docker; `recording.md` says what was run and seen, with no key, raw
  system prompt or raw request in it.
- It checks: the answer streams through unchanged; the door's counted cost against the bill the API reports
  (the catalog's prices, flagged unverified in `sandbox-door-catalog`); a budget refusal ends the run
  `budgetExceeded`; WebSearch with `web_search` allowed, and whether the API answers it with `pause_turn`, so that
  Claude Code sends the server tool's own blocks back (`sandbox-server-tools`); the headers the door drops.
- Findings become proposals or lines in the proposals that own them.

## Order

After `door-system-output-config`, whose door fix it waits for (its first runs on 2026-12-13 were all refused by the
door). It waits for the owner's key and must not hold up the changes after it.

## Impact

Crates: none.

Needs the owner's API key (K1, given 2026-12-13). Spends about the runs' budgets, $0.61, with a stop rule at $0.80
(design, decision 3).

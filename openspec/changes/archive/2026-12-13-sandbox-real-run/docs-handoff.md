# Docs handoff for sandbox-real-run

Version: none; this change touches no crate and is not released.

## What changed

None: a recording, with no code, docs or contracts changed. Four real runs reached the API through the door and its
count matched the bill (`recording.md`).

## 1. The example price of Claude Opus 5.5

**Where.** `docs/guide/agents.md`, `The LLM section`: the TOML example and the notes below it.
**Text.** Price `claude-opus-5-5` as Anthropic's pricing page did on 2026-12-13: `input = 4`, `output = 20`,
`cacheWrite5m = 5`, `cacheWrite1h = 8`, `cacheRead = 0.2` (0.05× input on this model), `serverToolRequest = 0.01`,
`contextTokens = 1000000`. The guide's $5, $25 and $0.50 are Claude Opus 5's. The cut's cost in the notes follows:
128,000 output tokens at $20 and 1M 1-hour cache writes at $8 make about $10.56 a cut, not $13.
**Caveats.** `llm.rs`'s rustdoc example and the E2E's `llm_section` hold the same old prices; they are code, for a
later change (`recording.md`, finding 1). The note "Give each model its highest price tier" against the example's
Haiku 5.5 at its lower tier is finding 2, not decided: leave both until it is.

## Blocking

None.

## Status

`openspec validate sandbox-real-run --strict` and the key check run; no doctest, link or skill route touched.

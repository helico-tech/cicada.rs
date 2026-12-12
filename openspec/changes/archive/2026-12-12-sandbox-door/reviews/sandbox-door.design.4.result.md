Verdict: not yet

## Blocking

1. **The agent sets the budget overshoot** (design.md, decisions 6 and 8). The agent holds the run token (ADR 0097, part 7), so its shell can send requests in parallel. Decision 8 does not say whether the budget is checked on arrival or when a request gets one of the 64 slots. On arrival, every waiting request passes after the budget is spent: no bound. At the slot, 64 requests without `message_start` still count nothing: up to 64 × (`contextTokens` input + `max_tokens` output). For untrusted authors this caps the host's spend. Fix: check at the slot; a small cap (Q1); the worst case in the handoff; a test of a waiting request refused.

2. **Server-tool result blocks have two readings** (decision 4). "It walks nothing else" clashes with "their inner `document` and `image` blocks checked". A `web_search_tool_result` holds `web_search_result` items, which "the same rules at every depth" refuse. A `web_fetch_tool_result` keeps its document at `content.content`, outside any block list. Name what is walked. Simplest: pass these blocks unwalked, as a listed server tool is already an exit.

## Notes

- No behaviour for an unwritable `/out` or a failed bind. Suggest: write an empty `usage.json` before `/ready`, else exit 2. No test of a non-streamed response's usage.
- `tool_reference` "names a tool the request already carries" reads as a check; under `mid-conversation-tool-changes` a tool can leave `tools`. Say it is not checked.
- "No HTTP stack without `door`" has no check in `scripts/ci/dependency-trees.sh`.
- Simpler: drop `models`, which repeats the keys of `prices`.
- Handoff: each mid-stream `overloaded_error` counts as a cut (128,000 output); Claude Code may retry it.

## Questions

- Q1: the cap on requests in flight. My pick: 8; extra requests only wait.

## Not checked

The live API reference (block shapes from memory); the musl image build. Nothing run.

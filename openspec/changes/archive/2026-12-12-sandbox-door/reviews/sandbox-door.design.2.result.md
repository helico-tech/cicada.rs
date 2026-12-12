Verdict: not yet

Round 1: B1, B4 and B5 are fixed. B2 and B3 are fixed in part (findings 2 and 3).

## Blocking

1. **Server tools pass inline (design 4).** The `anthropic-beta` header passes through. With `inline-tools-2026-09-15`, a `tool_addition` block (in a message or a `compaction` block's `tool_changes`) can carry a `tool_definition` of any tool, such as `web_fetch_*`, `code_execution_*` or `advisor_*`. The rule checks only `tools`. Fix: check every `definition` too, and allow-list the betas the pinned Claude Code sends. Add scenarios.
2. **Cut responses undercount (design 5).** (a) A client that drops before `message_start`, or drops a non-streamed request, counts 0 input. Up to the context window, 64 at once, repeatable. (b) Server-tool loops, compaction and advisor calls are counted in the final `message_delta`'s `iterations`. A cut before it counts them as 0. Fix (my pick): after the client drops, keep reading the upstream to the end. Only an upstream cut or SIGTERM counts the context window as input, plus `max_tokens`. Add a scenario.
3. **The walk refuses host schemas (design 4, new).** `submit_result`'s schema is the host's output schema (`mcp.rs`). If it has a property named `source` or `file_id`, every request of the run gets 403. Fix: skip `input_schema`, tool-use `input` and `output_config.format.schema`.

## Notes

- The advisor's `model` is not checked against `models`, and an unpriced iteration has no rule.
- Iteration entries have no `server_tool_use`, and `message_delta` has no `cache_creation` breakdown. Keep the top-level server-tool counts, and count cache writes outside a breakdown at the 1-hour price.
- Say that an error answer costs 0. Otherwise every 429 retry counts `max_tokens`.
- Code-execution outputs carry `file_id`, so allowing `code_execution` breaks the next turn.

## Not checked

What the pinned Claude Code sends. Whether a stream dropped before `message_start` is billed.

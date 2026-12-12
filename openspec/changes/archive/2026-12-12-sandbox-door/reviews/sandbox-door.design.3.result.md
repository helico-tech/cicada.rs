Verdict: not yet

## Blocking

B1. Nested blocks are not walked (design 4, "and nothing else"). A `document` with `source.type: "content"` holds
blocks, and the API types allow `image` there. A `url` image inside passes, and the API fetches it: an exit. Fix:
walk every block array inside a walked block (`document.source.content`, `search_result.content`) by the same rules.

B2. Decision 5 contradicts itself on a response without usage. Paragraph 1: output is `max_tokens`, a client drop
included. Paragraph 2: a client drop has usage; a cut counts `contextTokens` as input. "Without its usage" is
undefined: `message_start` always has usage, so "last value seen" gives about 1 output token. Fix: complete means
`message_stop` arrived. Otherwise output is `max_tokens` and input is `message_start`'s value; `contextTokens` only
when none came.

B3. Error paths without a scenario: bad config exits 2 (decision 1), SIGTERM writes the file and exits 0 (decision 7).
Neither is in the spec or Tests. An unreachable upstream has no decided answer. My pick: 502 `api_error`, free;
Claude Code retries it.

## Notes

1. Server-tool results: no mapping from result type to prefix (`bash_code_execution_tool_result`), and
   `server_tool_use` is refused, so it cannot work. Drop the clause.
2. `budgetExceeded`: cost reached, or a request refused? sandbox-door-llm maps it to the run's end. Overshoot is one
   answer per request in flight; parallel subagents make several.
3. The default feature puts aws-lc-sys (C) into the musl `rust:1.94-alpine` build of `images/agent/Dockerfile`.
   Build the `sandbox` target once.
4. HTTP only to loopback: sandbox-door-llm's Docker tests cannot use a fake upstream on the network.
5. The handoff should name architecture.md's `cicada-sandbox` row ("No door").

## Questions

Q1. An SSE `error` after `message_start`: a cut (my pick) or free?

## Not checked

The live API reference (B1 is from SDK types, from memory); an Alpine build.

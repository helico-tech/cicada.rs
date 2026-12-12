Verdict: not yet

## Blocking

B1. A `file` source passes inside a server-tool result (design decision 4; spec requirement 2).
Decision 4 passes a `P_tool_result` whole because "their insides are no block lists". But a `web_fetch_tool_result`
holds a `document` block. Its `source` may be `url` or `file` by the API's request types. With `web_fetch` listed, a
crafted result with a `file_id` makes the API read an organisation file, which the design
and the spec's SHALL refuse everywhere else. Fix: check each `image` or `document` inside these blocks by the
source and `file_id` rules, with a test.

## Notes

1. Decision 5: a cut counts its `message_start` input, but a later `message_delta` can raise the input. Count the last
   input seen.
2. Decision 5: say which model prices a response. Use the request's checked model; the response's `model` may be a
   dated id with no price.
3. The spec's SHALL text leaves out what its scenarios test: the block and beta allow-lists, the `tool_use` exception,
   `/ready`, exit 2 and SIGTERM.
4. `scripts/ci/feature-builds.sh` never builds `cicada-sandbox` with no features, `cli` alone or `door` alone. Add
   them.
5. For `sandbox-door-llm`: `--listen 0.0.0.0` also serves the outward network, but ADR 0097 says the token works only
   on the run's network. Listen on its address there.

## Questions for the owner

Q1. Each streamed `overloaded_error` that Claude Code retries is a cut: up to `contextTokens` plus 128,000 output
tokens, several dollars for an Opus-class model. A burst of API overload can end a run `budgetExceeded` with almost no
real spend. Accept? Pick: an `error` before `message_start` costs nothing; after it, it is a cut.

## Not checked

That the API reads a `file` source there: I only checked the request types, from memory. Ran no build or test. Did not read earlier
reviews.

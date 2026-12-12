Verdict: not yet

## Blocking

1. **Free failures undercount the bill** (decisions 5 and 8). A reset before the answer's headers is free. Without `stream: true`, headers come only after the whole answer, so an idle-connection drop on the route out (cloud NATs drop idle TCP within minutes) loses a billed answer of up to 128,000 tokens. The agent holds the token and can repeat it 8 at a time until the time limit. This breaks "not lower than the bill". Also two readings: an SSE `error` before `message_start` is "an error answer" (free) or "does not complete" (`contextTokens` plus `max_tokens`). Fix (my pick): only a connect failure or a non-2xx status is free; every other failure is a cut; TCP keepalive upstream. A scenario for each.

2. **Stale scenario** (spec, "A bad config"): "names a model without a price" cannot happen, as `prices`' keys are the models. Say what is meant: no price, or a price without `contextTokens`.

## Notes

1. Decision 6's worst case ignores server tools: `iterations` can bill several context windows in one response; `message_start` shows only the first. Say so in the handoff.
2. "No block has a `file_id`": say a key of the block or its `source`, so a `tool_use` `input` holding `file_id` passes. Test it.
3. Proposal: "(`sandbox-door-mcp` adds them)" has no line in that proposal. Add one or drop it.
4. Handoff: AGENTS.md's `cicada-sandbox` map row lists its modules; add `door`.
5. Unstated: how an `upstream` with a path joins `/v1/messages`; whether the key file's trailing newline is trimmed.

## Questions

Q1. For blocking 1, refuse `/v1/messages` without `stream: true` instead? Simpler, no JSON usage path; but the recording saw no stream errors, so a non-streaming fallback in Claude Code is not ruled out. My pick: the cut rule.

## Not checked

Live API reference: billing of a dropped connection, an SSE `error` before `message_start`. Nothing built or run.

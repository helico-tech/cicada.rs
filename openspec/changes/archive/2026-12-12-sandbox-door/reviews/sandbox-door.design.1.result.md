Verdict: not yet

## Blocking

1. **Unknown fields pass (design 4).** The API already has fields the rules miss. `thread` continues another run's thread (same key) and gets its conversation and tools. `fallbacks` runs a model not in `models`. `speed: "fast"` costs 2x. Fix: allow-list the top-level fields. Images pin Claude Code, so this is cheap.
2. **Org files (design 4).** A `container_upload` block names a `file_id` with no `source`. The `_2026…` web tools start code execution, which reads it. Fix: walk the whole body. Each `source` object must be base64, text or content; a string `source` passes. Refuse any `file_id`. Check `count_tokens` too.
3. **Undercount (design 5).** (a) An agent can read a stream, then drop it before the last `message_delta`: no output counts. A cut or SIGTERM does the same. Count `max_tokens` then, with a scenario. (b) Compaction, fallbacks and the advisor bill in `usage.iterations`: sum those, each at its model's price. (c) 1h cache writes cost 2x, 5m ones 1.25x. (d) Haiku 5.5 costs more above 100K input. (e) Take input from the last `message_delta` too.
4. **`mcpServers: bool`** goes against the proposal and ADR 0097 §7: `true` lets any URL through. Refuse `mcp_servers` here; MCP is `sandbox-door-mcp`'s.
5. **Duplicate keys.** serde_json keeps the last one; the upstream may keep the first. Forward the checked body, re-serialised.

## Notes

- reqwest follows redirects and keeps `x-api-key`. Set `Policy::none()`.
- With `web_fetch` or `web_search` on, the upstream is an exit; the catalog must mark it.

## Questions

- Q1: Open requests can overshoot the budget by hundreds of USD. Accept it, or count `max_tokens` × output price per open request (my pick)?

## Not checked

The live API docs (I used a 2026-11 reference). What the pinned Claude Code sends. No way found to learn the key except the redirect.

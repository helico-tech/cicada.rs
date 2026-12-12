# What the pinned Claude Code sends to the Anthropic API

Recorded on 2026-12-12 for design decisions 3 to 6 (the owner's pick D1: B). Claude Code 2.1.346 in the agent image
(`images/agent/Dockerfile`, target `claude-code`), against a fake upstream on an internal Docker network, so no request
left the machine and no real key was used. `ANTHROPIC_BASE_URL` pointed at the fake, as it will at the door. The raw
records hold Claude Code's own system prompt and are not kept here.

## Method

A small Node server logged every request (method, URL, headers, body) and answered as the Messages API does: a valid
SSE stream, scripted per run to make Claude Code use Bash, load deferred tools through `ToolSearch`, start a subagent,
call WebSearch and WebFetch, compact, and call `submit_result`. Run 1 was `cicada-sandbox run` itself with an output
schema, which completed with a valid result; runs 2 to 10 called `claude` with the runner's flags
(`-p --output-format stream-json --verbose --include-partial-messages`, `--permission-mode bypassPermissions`, the
runner's MCP config), with and without `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` (the runner's settings always set it),
once through a logging proxy, once with `ENABLE_TOOL_SEARCH=false`, once with a fake that refuses server tools. To
record again after a Claude Code bump, repeat this against the new image.

## Main turns (82 requests)

- Always `POST /v1/messages?beta=true` with `stream: true`; never `count_tokens`, never without the query.
- Headers: `accept: application/json`, `content-type: application/json`, `anthropic-version: 2023-06-01`,
  `anthropic-beta`, `x-api-key` (never `Authorization`), and also `user-agent: claude-cli/2.1.346 (external, sdk-cli)`,
  `x-app: cli`, `anthropic-dangerous-direct-browser-access`, `x-claude-code-session-id` (and `x-claude-code-agent-id`
  in a subagent), `x-stainless-*`, `accept-encoding`.
- `anthropic-beta`, in varying order: `claude-code-20250219`, `interleaved-thinking-2025-05-14`,
  `context-management-2025-06-27`, `per-turn-control-2026-07-01`, `mid-conversation-tool-changes-2026-07-01`,
  `thinking-token-count-2026-05-13`, `effort-2025-11-24`; on the main turn `thinking-display-updates-2026-08-18`; with
  tool search on (the default) `advanced-tool-use-2025-11-20`; on a compaction request `fallback-credit-2026-06-01`,
  without which auto-compaction fails.
- Models: the one `--model` names, or `claude-opus-5-5` by default; a subagent may ask for `haiku`
  (`claude-haiku-5-5`). No small-model side requests in `-p` mode.
- Fields: `model`, `messages`, `system`, `tools`, `metadata` (`{"user_id": "<a JSON string>"}`), `max_tokens`
  (**always 128000**, side requests too), `thinking` (`{"type":"adaptive","display":"updates"}`, `"omitted"` in a
  subagent), `context_management` (`{"edits":[{"type":"clear_thinking_20251015","keep":"all"}]}`), `output_config`
  (`{"effort":"medium"}`), `stream`. No `tool_choice` on main turns.
- Tools: none has a `type`. With tool search on, deferred tools carry `defer_loading: true`, among them the runner's
  `mcp__cicada__submit_result`.
- Messages have the roles `user`, `assistant` and `system` (the environment, the deferred tool list).
- Blocks: `system` is three `text` blocks; user content `text` and `tool_result`; assistant content `text`,
  `thinking` and `tool_use`. `tool_result.content` is a string, `text` blocks, or **`tool_reference`** blocks
  (`{"type":"tool_reference","tool_name":"…"}`), which `ToolSearch` returns each time it loads a deferred tool.
  `cache_control` is only `{"type":"ephemeral"}`.
- Never seen: `source` of any kind, `image`, `document`, `search_result`, `redacted_thinking`, `file_id`,
  `mcp_servers`, `container`, `stop_sequences`, `temperature`, `top_k`, `top_p`, tool `type: "custom"`.
- Bodies of 33 to 81 KB.

## Side requests

- **WebSearch**, one per call: the main model and headers, the betas without the main-turn-only ones, `tool_choice
  {"type":"auto"}`, no `thinking` or `context_management`, and the server tool
  `{"type":"web_search_20250305","name":"web_search","max_uses":8}`. Refused with 403 `permission_error`, WebSearch
  returns an error result and the run goes on.
- **WebFetch's summary**: the same with `tools: []`, sent only after Claude Code fetched the page itself, which first
  asks `api.anthropic.com` (`/api/web/domain_info`) whether the domain is allowed; without that host WebFetch refuses
  every page.
- **Compaction**: the main turn's body with a last user `text` block, the betas plus `fallback-credit-2026-06-01`.
- `HEAD /api/hello` to the base URL, only with nonessential traffic on (never under the runner); a 404 is ignored.
- Other hosts: only `api.anthropic.com` (bootstrap, event logging and WebFetch's check; with nonessential traffic off,
  only WebFetch's check).

## Against the design as it stood

1. `tool_reference` blocks were refused: every run with a schema would end `invalidOutput`.
2. The default empty `betas` refused every request.
3. `max_tokens` 128000 made each reservation of decision 6 a full answer of the model, refusing early.
4. The server tool `web_search_20250305` is refused unless `serverTools` names it, as intended.

Not recorded: the real API's answers, and whether the headers the door drops matter to it; image and PDF blocks.

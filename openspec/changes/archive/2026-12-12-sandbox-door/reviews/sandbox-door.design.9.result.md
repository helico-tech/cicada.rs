Verdict: not yet

## Blocking

B1. The answer's headers are not decided (design.md decision 5, "status and body as the upstream sent them"; spec "The door passes the answer through"). One reading passes no header at all. A non-streamed answer then reaches the client without `content-type`, and the Anthropic SDK reads an answer without a JSON `content-type` as plain text. `sandbox-door-budget` decision 4 expects Claude Code to fall back to non-streamed requests, and `count_tokens` is never streamed. Fix: name the headers passed (`content-type`, `request-id`, `retry-after`, `x-should-retry`), drop hop-by-hop headers and `content-length`, and add a scenario where a JSON answer arrives with its `content-type`.

## Notes

1. The block keys come from a fake's answers (recording.md: "Not recorded: the real API's answers"). Claude Code sends assistant blocks back as the API gave them. So a key that only the real API adds (perhaps `caller` on `tool_use` under `advanced-tool-use-2025-11-20`) fails every run at its second turn. Take the answer-side keys from the API reference with the listed betas, and add a live check to `sandbox-door-llm`'s findings.
2. Is `?beta=true` sent upstream? Say so. I would forward it.
3. Statuses: a body over 32 MiB gets axum's 413 (the API's status too), but decision 4 says 403 for everything else. And does a request without the token to `/v1/files` get 401 or 404? State both.
4. Decision 1 says "the format is whole here", but `sandbox-door-budget` decision 1 adds `budget` to `DoorFile`.
5. The proposal's "(`sandbox-door-mcp` adds the door's own)" and that proposal's "lets the door's own MCP server through" read as if the API's `mcp_servers` reaches the door, which is on an internal network. Claude Code reaches the door's MCP directly. Fix the line in `sandbox-door-mcp`.

## Questions for the owner

Q1. Should there be one recorded run against the real API, with a real key, before `sandbox-door-llm`'s catalog is final? My pick: yes.

## Not checked

No build or test (nothing is built yet). SDK and API behaviour comes from what I know, not from a run. The aws-lc-sys musl build on Alpine. I did not read the earlier review rounds.

Verdict: not yet

## Blocking

B1. The rule order is unsettled (design.md, decisions 2 and 4). `llm.serverTool` comes "after `llm.model`", but the tools' marks join `Marks` "before `trifecta`". `sandbox-egress-catalog` (built at c7b62099) runs `trifecta` before `llm.*`. The list on `Refusal` is stable, so settle it now. My pick: make `trifecta` the catalog's last rule, so every part (MCP tools later too) is looked up first. Name the move in Breakage.

B2. The spec's own check refuses a repeated or 17th name, but no rule, place or scenario is named. My pick: drop both checks. The catalog refuses unknown names and uses a repeated one once, as it does a mount named twice. The 256 KiB cap bounds the list.

B3. specs/agent-spec has no scenario for two error paths in Tests: a bad catalog key fails to load, and the run's check refuses a host policy's bad name (`llm.invalid`).

## Notes

1. Decision 3: `ResolvedLlm::server_tools(self, names)` checks "against the config", which `ResolvedLlm` does not hold. Pass it `&LlmConfig`, and say what `ResolvedLlm::check` checks of a name.
2. A key that is a prefix of another (`web`, `web_search`) lets the longer tool through under the shorter key's marks. Refuse such keys at load, or say so in the handoff.
3. Handoff: Claude Code's WebFetch uses the egress proxy, not the `web_fetch` server tool. Only WebSearch uses a server tool (recording.md).
4. "The recorded real-API run" (R1 of `sandbox-door-llm`) has no change or file. Give the `pause_turn` check an owner.
5. ADR 0097 part 1 has one spec field for tools, but this change uses `harness.serverTools`. Say why, so `sandbox-door-mcp` does not pick a third place.

## Questions for the owner

None.

## Not checked

No build or tests were run. Not checked: how Claude Code handles `pause_turn`, and `sandbox-door-mcp` beyond its proposal.

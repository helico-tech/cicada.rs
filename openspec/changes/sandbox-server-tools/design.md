# Design

A Claude Code run may use the API's server tools the catalog names, and the trifecta rule sees them (ADR 0097,
parts 2 and 7). The door already lets a server tool through by type prefix (`DoorFile.server_tools`, `sandbox-door`)
and prices its requests (`serverToolRequest`); nothing fills that list yet. Crate: `cicada-agents`. Version: the
unreleased one.

## Decisions

1. **The catalog.** `LlmConfig.server_tools: BTreeMap<String, ServerToolConfig { marks }>`, keyed by the type prefix
   the door matches, such as `web_search` (Claude Code's WebSearch sends `web_search_20250305`): lowercase letters,
   digits and `_`, not empty. `marks` default to `[untrusted, exit]`, as a search reads the world and its query goes
   out; a server tool is an `exit` whatever its list says, as a profile is. Not taken: one switch for all server
   tools, which hides what each brings.

2. **The spec.** `HarnessSpec::ClaudeCode.server_tools: Vec<String>` (default empty, at most 16, no repeat), names of
   the catalog's server tools; an unknown one is refused with `llm.serverTool`, after `llm.model`. Not taken: every
   catalog tool for every run, which puts the web in runs that never asked for it.

3. **The answer.** `ResolvedLlm.server_tools: Vec<String>`, set by `ResolvedLlm::server_tools(self, names)`, which
   checks each name against the config (`LlmError`), so a host's own policy gives them as the catalog does;
   `ResolvedLlm::new` sets none. `DoorContainer::inputs` writes them into `/in/door.json`'s `serverTools`. The run's
   check step checks them again with the rest of `ResolvedLlm` (`llm.invalid`).

4. **The rule.** Each server tool of the spec joins the run's `Marks` (`sandbox-egress-catalog`), as
   `serverTool web_search`, before `trifecta` is checked; a run with a private mount and WebSearch is refused unless
   the host marks one of them otherwise.

5. **Cost.** No cap of its own: the door counts each server-tool request at the model's `serverToolRequest` price
   against the run's budget. That count is an estimate that can be lower than the bill (`DoorUsage`); the handoff
   says so. Not taken: a cap on server-tool requests per run, which no host asks for.

## Not in this change

The door refuses a server tool's own blocks (`server_tool_use`, `web_search_tool_result`) in a request. Claude Code's
WebSearch is a single side request (`sandbox-door/recording.md`), so it sends none back, unless the API answers it
with `pause_turn` and Claude Code continues the turn. The recorded real-API run checks that; if it happens, the door
lets an allowed tool's blocks through in a change of its own.

## Tests

`cicada-agents`: a catalog with `serverTools.web_search` reads from TOML with its default marks; a bad key fails to
load; a spec asking `web_search` resolves with it in `ResolvedLlm.server_tools`, and an unknown name is refused
(`llm.serverTool`); a repeat or a 17th name is refused by the spec's check; the door's inputs hold `serverTools`; a
private mount with `web_search` is refused (`trifecta`, naming `serverTool web_search`), and resolves with the mount
marked `[]`; `ResolvedLlm::server_tools` refuses an unknown name; the run's check refuses a host policy's empty name
(`llm.invalid`).

## Breakage

- `HarnessSpec::ClaudeCode` gains `server_tools` (a field-by-field builder adds it). New public items:
  `ServerToolConfig`, `LlmConfig.server_tools`, `ResolvedLlm.server_tools` and its setter; the rule `llm.serverTool`
  in the list on `Refusal`. The contract snapshots are regenerated; `AGENTS_VERSION` rises again only if 0.37.0 is
  released before this lands.
- Handoff: the agents guide (server tools in the catalog and the spec, their marks, the estimate), the rules' list.

# Design

A Claude Code run may use the API's server tools the catalog names, and the trifecta rule sees them (ADR 0097,
parts 2 and 7). The door already lets a server tool through by type prefix (`DoorFile.server_tools`, `sandbox-door`)
and prices its requests (`serverToolRequest`); nothing fills that list yet. Crate: `cicada-agents`. Version: the
unreleased one.

## Decisions

1. **The catalog.** `LlmConfig.server_tools: BTreeMap<String, ServerToolConfig { marks }>`, keyed by the type prefix
   the door matches, such as `web_search` (Claude Code's WebSearch sends `web_search_20250305`): lowercase letters,
   digits and `_`, not empty, and no key the start of another (`web` and `web_search`), as the door would let the
   longer one through under the shorter one's marks (round 1, note 2); the catalog refuses such a key when it loads.
   `marks` default to `[untrusted, exit]`, as a search reads the world and its query goes out; a server tool is an
   `exit` whatever its list says, as a profile is. Claude Code's WebFetch is no server tool: it fetches through the
   egress proxy (`sandbox-egress-run`) and only summarises through the LLM; the handoff says so (round 1, note 3).
   Not taken: one switch for all server tools, which hides what each brings.

2. **The spec.** `HarnessSpec::ClaudeCode.server_tools: Vec<String>` (default empty), names of the catalog's server
   tools; an unknown one is refused with `llm.serverTool`, after `llm.model`, and a name given twice is used once, as
   a mount is; the spec's size cap bounds the list (round 1, B2). They sit in the harness, not in ADR 0097's
   top-level `tools`, as they are the LLM's and mean nothing to a `command` run; the top-level `tools` stay for the
   host app's MCP tools (`sandbox-mcp-catalog`) (round 1, note 5). Not taken: every catalog tool for every run, which
   puts the web in runs that never asked for it.

3. **The answer.** `ResolvedLlm.server_tools: Vec<String>`, set by `ResolvedLlm::server_tools(self, config:
   &LlmConfig, names)`, which refuses a name the config does not hold (`LlmError`), so a host's own policy gives them
   as the catalog does; `ResolvedLlm::new` sets none (round 1, note 1). `DoorContainer::inputs` writes them into
   `/in/door.json`'s `serverTools`. The run's check step checks them again with the rest of `ResolvedLlm`
   (`llm.invalid`): each name by the key rule of decision 1, which is all a resolved run can check without the
   catalog.

4. **The rule.** Each server tool of the spec joins the run's `Marks` (`sandbox-egress-catalog`), as
   `serverTool web_search`; a run with a private mount and WebSearch is refused unless the host marks one of them
   otherwise. `trifecta` moves to the catalog's last rule, after `llm.*`, so every part is looked up before the marks
   are judged, the MCP tools' too when they come (round 1, B1).

5. **Cost.** No cap of its own: the door counts each server-tool request at the model's `serverToolRequest` price
   against the run's budget. That count is an estimate that can be lower than the bill (`DoorUsage`); the handoff
   says so. Not taken: a cap on server-tool requests per run, which no host asks for.

## Not in this change

The door refuses a server tool's own blocks (`server_tool_use`, `web_search_tool_result`) in a request. Claude Code's
WebSearch is a single side request (`sandbox-door/recording.md`), so it sends none back, unless the API answers it
with `pause_turn` and Claude Code continues the turn. The run against the real API, `sandbox-real-run` (a proposal of
its own, waiting for the owner's key), checks that; if it happens, the door lets an allowed tool's blocks through in a
change of its own (round 1, note 4).

## Tests

`cicada-agents`: a catalog with `serverTools.web_search` reads from TOML with its default marks; a bad key, or `web`
beside `web_search`, fails to load; a spec asking `web_search` resolves with it in `ResolvedLlm.server_tools`, a name
given twice once, and an unknown name is refused (`llm.serverTool`); the door's inputs hold `serverTools`; a private
mount with `web_search` is refused (`trifecta`, naming `serverTool web_search`), and resolves with the mount marked
`[]`; a spec with both an unknown model and the three marks is refused `llm.model`, as `trifecta` comes last;
`ResolvedLlm::server_tools` refuses an unknown name; the run's check refuses a host policy's bad name
(`llm.invalid`).

## Breakage

- `HarnessSpec::ClaudeCode` gains `server_tools` (a field-by-field builder adds it). New public items:
  `ServerToolConfig`, `LlmConfig.server_tools`, `ResolvedLlm.server_tools` and its setter; the rule `llm.serverTool` in
  the list on `Refusal`, and `trifecta` moved to its end (in 0.37.0, unreleased, so no released order changes). The
  contract snapshots are regenerated; `AGENTS_VERSION` rises again only if 0.37.0 is released before this lands.
- Handoff: the agents guide (server tools in the catalog and the spec, their marks, the estimate, WebFetch going
  through the egress proxy and not a server tool), the rules' list with `trifecta` last.

## Design review

Round 1 (`sandbox-server-tools.design.1`, not yet): B1 `trifecta` the catalog's last rule; B2 no repeat or count
check, a repeat used once; B3 the bad key and the host policy's bad name in the spec. Notes taken: the setter takes
the config; no key the start of another; WebFetch is no server tool; the `pause_turn` check owned by
`sandbox-real-run`; why the harness holds them.

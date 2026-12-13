# Design

The catalog's MCP servers and a run's tools (ADR 0097, parts 1, 2 and 7), in the catalog only; the door serves them
in `sandbox-door-mcp` and the run wires them in `sandbox-mcp-run`. Crate: `cicada-agents`. Version: the unreleased
one.

## Decisions

1. **The servers.** `CatalogConfig.mcp: BTreeMap<String, McpServerConfig { url, secret, tools }>`, keyed by 1 to 32
   lowercase letters, digits and `-` (no `_`, so the first `__` of the door's `<server>__<tool>` ends the server;
   `sandbox-door-mcp`'s design review 1), not `app`, which is kept for the app's own tools (`sandbox-app-tools`); a
   short plain name leaves room for the door to name each tool within the API's limit on tool names (round 1, note
   2). `url` is checked by the door's `upstream_base` rule (`https`, or `http` to a loopback address for tests) and
   kept as written, a trailing `/` included (GitHub's ends in `/mcp/`). `secret`: an optional secret name
   (`check_secret_name`), whose value the door sends as `Authorization: Bearer`; none for a server that needs no
   credential. `tools`: at least one, `BTreeMap<String, McpToolConfig { marks }>`, keyed by the tool's name as the
   server lists it (1 to 64 characters of `A-Z a-z 0-9 _ -`), and refused when the name Claude Code gives it,
   `mcp__door__<server>__<tool>` (`sandbox-door-mcp` names it `<server>__<tool>`), is over 64 characters, the API's
   limit on a tool's name.

2. **The spec.** `RunSpec.tools: Vec<String>` (default empty), each `<server>/<tool>`, checked by the spec's own
   check after `egress.harness`: first `tool.name`, then `tool.harness`, which refuses a `command` spec's tools, as a
   `command` run has no door (`sandbox-door-command` lifts it with `egress.harness`). The catalog refuses a server or
   tool it does not list with `tool.unknown`, after `egress.unknown`; a tool given twice is used once. Not taken: a
   whole server (`github/*`), which hides from the author and the rule what each tool brings; tools inside the
   `claudeCode` harness, where the LLM's own server tools are (`sandbox-server-tools`), as ADR 0097 keeps the app's
   and remote tools in the spec's `tools`.

3. **The marks.** A tool's `marks` are required: a tool reaches whatever its server's credential opens, which the
   catalog cannot see, so the host says what each brings, and a catalog with an unmarked tool fails to load (round 1,
   note 1). No mark is forced: a read-only tool may be marked without `exit`, and `[]` is allowed. Each tool of the
   spec joins the run's `Marks` as `tool github/create_issue`; `trifecta` stays the catalog's last rule. Not taken: a
   default, all three or `[untrusted, exit]`, which leaves the host's mistake to an author's refusal or lets private
   data out.

4. **The answer.** `Resolved.tools: Vec<ResolvedServer { name, url, secret, tools }>`, one per server, in the
   catalog's order, `#[non_exhaustive]` with `new`; `Resolved::new` sets none. The run's check step checks them again
   with decision 1's rules, the reserved `app` included, else `tool.invalid`, as it does the LLM and the egress
   (round 1, B1). Until `sandbox-mcp-run` the run gives the agent no tools: a spec that asks for some is accepted and
   gets none, and if a release comes between, its changelog says so (round 1, Q1, decided in the loop).

## Tests

`cicada-agents`: a catalog with a server and two marked tools reads from TOML; the name `app`, an upper-case or
33-character name, a bad URL, a bad secret name, a server without tools, a bad tool name or a tool without marks fails
to load; a spec asking `github/create_issue` resolves it under its server; a bad name is refused (`tool.name`), a
`command` spec's tool too (`tool.harness`), an unknown server or tool (`tool.unknown`); a repeat is used once; a tool
marked with all three is refused (`trifecta`, naming the tool), one marked `[untrusted, exit]` resolves; a host
policy's server named `app` or with a bad URL is refused at the run's check (`tool.invalid`). The spec's JSON with
`tools` round-trips; without it, as before.

## Breakage

- New public items: `McpServerConfig`, `McpToolConfig`, `CatalogConfig.mcp`, `RunSpec.tools`, `ResolvedServer`,
  `Resolved.tools`; the rules `tool.name`, `tool.harness`, `tool.unknown` and `tool.invalid` in the list on
  `Refusal`. The contract snapshots are regenerated; `AGENTS_VERSION` rises again only if 0.37.0 is released before
  this lands.
- Handoff: the agents guide (MCP servers in the catalog, a run's tools, the marks each tool needs), the rules' list.

## Design review

Round 1 (`sandbox-mcp-catalog.design.1`, not yet): B1 scenarios for `tool.name` and `tool.invalid` (in `agent-run`),
the bad secret and tool names, the reserved name at the run's check. Notes taken: marks required; only `app` reserved,
short plain server names, tool names of `A-Z a-z 0-9 _ -`; `sandbox-door-command` lifts `tool.harness`; the URL kept
as written; the rules' order; the requirement's wording. Q1, decided in the loop: accepted, with a changelog line if a
release comes between.

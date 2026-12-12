# Design

The catalog's MCP servers and a run's tools (ADR 0097, parts 1, 2 and 7), in the catalog only; the door serves them
in `sandbox-door-mcp` and the run wires them in `sandbox-mcp-run`. Crate: `cicada-agents`. Version: the unreleased
one.

## Decisions

1. **The servers.** `CatalogConfig.mcp: BTreeMap<String, McpServerConfig { url, secret, tools }>`, keyed by a catalog
   name (`is_name`), not `app`, `cicada` or `door`: `app` is kept for the app's own tools (`sandbox-app-tools`), the
   other two are Claude Code's MCP servers of a run. `url` by the door's `upstream_base` rule (`https`, or `http` to
   a loopback address for tests), checked when the catalog is made. `secret`: an optional secret name
   (`check_secret_name`), whose value the door sends as `Authorization: Bearer`; none for a server that needs no
   credential. `tools`: at least one, `BTreeMap<String, McpToolConfig { marks }>`, keyed by the tool's name as the
   server lists it (1 to 128 characters of `A-Z a-z 0-9 _ - .`, MCP's rule).

2. **The spec.** `RunSpec.tools: Vec<String>` (default empty), each `<server>/<tool>`, checked by the spec's own
   check (`tool.name`, after `egress.harness`), with a `command` spec's tools refused (`tool.harness`), as a
   `command` run has no door (`sandbox-door-command` lifts both). The catalog refuses a server or tool it does not
   list with `tool.unknown`, after `egress.unknown`; a tool given twice is used once. Not taken: a whole server
   (`github/*`), which hides from the author and the rule what each tool brings; tools inside the `claudeCode`
   harness, where the LLM's own server tools are (`sandbox-server-tools`), as ADR 0097 keeps the app's and remote
   tools in the spec's `tools`.

3. **The marks.** A tool's `marks` default to `[private, untrusted, exit]`: a tool reaches whatever its server's
   credential opens, which the catalog cannot see, so a run with an unmarked tool is refused until the host says what
   it brings. No mark is forced: a read-only tool may be marked without `exit`. Each tool of the spec joins the run's
   `Marks` as `tool github/create_issue`; `trifecta` stays the catalog's last rule. Not taken: `[untrusted, exit]`
   as a profile's, since a profile reaches only listed public hosts while a tool's server may hold private data.

4. **The answer.** `Resolved.tools: Vec<ResolvedServer { name, url, secret, tools }>`, one per server, in the
   catalog's order, `#[non_exhaustive]` with `new`; `Resolved::new` sets none. The run's check step checks them again
   (each name, the URL's rule, the secret's name), else `tool.invalid`, as it does the LLM and the egress. Until
   `sandbox-mcp-run` the run gives the agent no tools: a spec that asks for some is accepted and gets none.

## Tests

`cicada-agents`: a catalog with a server and two tools reads from TOML with the default marks; a reserved name, a bad
URL, a bad secret name, a server without tools or a bad tool name fails to load; a spec asking `github/create_issue`
resolves it under its server; a bad name is refused (`tool.name`), a `command` spec's tool too (`tool.harness`), an
unknown server or tool (`tool.unknown`); a repeat is used once; a spec with one unmarked tool is refused (`trifecta`,
naming the tool), and resolves when the host marks it `[untrusted, exit]`; a host policy's bad server is refused at
the run's check (`tool.invalid`). The spec's JSON with `tools` round-trips; without it, as before.

## Breakage

- New public items: `McpServerConfig`, `McpToolConfig`, `CatalogConfig.mcp`, `RunSpec.tools`, `ResolvedServer`,
  `Resolved.tools`; the rules `tool.name`, `tool.harness`, `tool.unknown` and `tool.invalid` in the list on
  `Refusal`. The contract snapshots are regenerated; `AGENTS_VERSION` rises again only if 0.37.0 is released before
  this lands.
- Handoff: the agents guide (MCP servers in the catalog, a run's tools, their marks and why a tool is refused until
  marked), the rules' list.

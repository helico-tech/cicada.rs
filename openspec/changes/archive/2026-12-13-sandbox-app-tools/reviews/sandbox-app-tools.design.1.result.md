Verdict: not yet

## Blocking

B1. The provider cannot reach actors (design.md, decisions 2-3). `with_tools` comes before `App` builds the system, `ToolCall` has no system, and `tools_router`'s `system` has no stated use. `sandbox-actor-tool` needs one, so it would redo this API. "An error at start" has two readings; the signature returns `Router`. Fix: `tools_router(&self, system, provider, secret) -> Result<Router, _>`, the provider built in the `App::http` closure, no `with_tools`.

B2. The bearer check is under-specified (decision 3). The door trims its credential, but `FolderSecrets` keeps `\n`: without the same trim, every call is `401`. A store without the secret (`Ok(None)`) has no status; I pick `503`. An empty secret lets `Bearer ` in. Refuse it and use ADR 0087's 32-character minimum.

B3. Error paths without a scenario: in agent-run, a provider error, a failing store and a bad `Resolved.app` (`tool.invalid`, no requirement either); in agent-spec, `tool.unknown` for an unlisted `app/<tool>` or no section.

## Notes

N1. Two behaviours in 3 crates, at the 5-task limit. Split: the provider and route first, then the wiring and E2E.
N2. The secret name is in two places. If they differ, the agent gets no app tools and nothing says so. Give `app` its own type with `secret: String`, as `McpServerConfig`'s rustdoc is wrong for it.
N3. A URL ending in `/` gives `//agent-runs/…`: trim it first.
N4. Handoff: merge the route outside the host's auth layer. The secret calls any provider tool as any run.
N5. `host.docker.internal` exists only on Docker Desktop: say the E2E runs only there.

## Questions

Q1. Split per N1? My pick: yes.

## Not checked

sandbox-door-mcp's code (not built), Docker Desktop reaching a loopback listener, MCP wire details. No build or tests; `openspec validate --strict` passes.

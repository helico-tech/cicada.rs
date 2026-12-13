# Design

An app offers its agents its own tools (ADR 0097, parts 7 and 9). To the door the app is one more MCP server, named
`app`: the node serves the app's tools as MCP over HTTP on a route the host merges, and the run gives its door that
route, so `sandbox-door-mcp`'s endpoint and `sandbox-mcp-run`'s wiring (the secret, the key file, the usage and the
end) work for it unchanged. `ActorTool` follows in `sandbox-actor-tool`. Crates: `cicada-agents`, `cicada-sandbox` (one
rule of the door), `cicada-e2e`. Version: the unreleased one.

## Decisions

1. **The catalog.** `CatalogConfig.app: Option<McpServerConfig>`, the same type as a remote server's
   (`sandbox-mcp-catalog`), with two differences: `url` may be `http` to any host, as it is the app's own node on the
   host's own network, and `secret` is required, as it is the route's only check. A spec asks `app/<tool>` in
   `tools`; the catalog resolves it from this section, with `tool.unknown` for a tool it does not list or a catalog
   without the section. The tools' marks count as a remote server's do. `Resolved.app: Option<ResolvedServer>` holds
   them, apart from `Resolved.tools`, where the run's check keeps refusing the name `app`; the run's check takes
   `Resolved.app` with decision 1's rules, else `tool.invalid`. Not taken: `app` as an entry of `mcp`, which would
   let `http` into the servers that cross the internet.

2. **The provider.** In `cicada-agents`:
   ```rust
   #[async_trait]
   pub trait ToolProvider: Send + Sync + 'static {
       fn tools(&self) -> Vec<ToolDef>;                                    // name, description, input schema
       async fn call(&self, call: ToolCall) -> Result<Value, ToolError>;   // run, tool, input
   }
   ```
   `ToolCall.run` is the run's `ActorAddress`. The rustdoc says a call may arrive twice (the agent asks again after
   the door's time limit), so a tool is kept safe to repeat. `AgentRuns::with_tools(provider, secret)` sets it with
   the secret name the route checks, the catalog's `app.secret`.

3. **The route.** `AgentRuns::tools_router(&self, system) -> Router`, merged by the host as the transcript's is
   (`App::http`): `POST /agent-runs/<type>/<key>/mcp`, MCP's streamable HTTP of `2025-06-18` (and `2025-03-26`),
   answered as `application/json`, no session: `initialize`, `notifications/initialized`, `ping`, `tools/list` (the
   provider's tools, all of them: the door lists only the run's), `tools/call` (a tool the provider does not have is
   JSON-RPC `-32602`; `Ok` is a text content of the value, a string as it is, other values as JSON, with the value as
   `structuredContent` when it is an object; `Err` is `isError: true` with the error's text); another method
   `-32601`; `GET` `405`; a body over 4 MiB `413`. The bearer is checked against the secret, read from the
   `SecretStore` at each request and compared in constant time; a wrong or missing one is `401`, a store that fails
   `503`. The route is outside `serve`'s token check (ADR 0087), as a host's merged routes are, so its own check is
   its boundary. Without `with_tools` or `with_secrets`, `tools_router` is an error at start. Not taken: a scope of
   ADR 0087, which a host-merged route does not get; a token per run, which the route would check against the run's
   state.

4. **The door.** The run's door step turns `Resolved.app` into the door's server `app`, at
   `<url>/agent-runs/<type>/<key>/mcp` with the key percent-encoded, beside the remote ones; the secret step reads its
   secret as it reads theirs. The door allows `http` to any host for the server named `app` alone; every other
   server keeps `upstream_base`'s rule. The node is reached from the door's egress network: the operations handoff
   says so.

## Tests

`cicada-agents`: a catalog's `app` section reads from TOML, with `http`; one without a secret or tools fails to load;
`app/<tool>` resolves into `Resolved.app` with its marks counted, an unknown one is `tool.unknown`; the run's check
takes an `http` URL in `Resolved.app` and refuses a bad one (`tool.invalid`); the route, with a test provider and an
in-memory secret store: `initialize`, `tools/list`, a call with the run from the path, a tool error, an unknown tool
`-32602`, a wrong or missing bearer `401`, a failing store `503`, `GET` `405`, a large body `413`; the door's inputs
hold the server `app` at the run's path. `cicada-sandbox`: a door file with `app` over `http` to a non-loopback host
parses, another server over it does not. E2E (`AgentRunDockerTest`): the test process serves `tools_router` where the
door reaches it (`host.docker.internal` on this Mac's Docker); the fake `claude` lists `app__echo`, calls it and gets
its answer, and a tool outside the run's list is `-32602`; the end counts the call.

## Breakage

- New public items: `ToolProvider`, `ToolDef`, `ToolCall`, `ToolError`, `AgentRuns::with_tools`,
  `AgentRuns::tools_router`, `CatalogConfig.app`, `Resolved.app`. Contract snapshots regenerated if a contract moves.
- Images: a door image older than this change refuses the `app` server over `http` (exit 2), so the run fails
  (`door`); the door and agent images are rebuilt with the release.
- Handoff: the agents guide (offering the app's tools: the provider, `with_tools`, merging `tools_router`, the
  catalog's `app` section, what a call looks like to the agent, `mcp__door__app__<tool>`); operations (the node's
  route reachable from the egress network, the secret on every node and the route behind the host's own TLS where it
  crosses machines).

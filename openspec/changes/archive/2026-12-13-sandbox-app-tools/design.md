# Design

An app offers its agents its own tools (ADR 0097, parts 7 and 9). To the door the app is one more MCP server, named
`app` (`sandbox-app-tools-run`): this change brings the trait a host implements and the route that serves it as MCP
over HTTP, so `sandbox-door-mcp`'s endpoint and `sandbox-mcp-run`'s wiring work for it unchanged. Crate:
`cicada-agents`. Version: the unreleased one.

## Decisions

1. **The provider.**
   ```rust
   #[async_trait]
   pub trait ToolProvider: Send + Sync + 'static {
       fn tools(&self) -> Vec<ToolDef>;                                    // name, description, input schema
       async fn call(&self, call: ToolCall) -> Result<Value, ToolError>;   // run, tool, input
   }
   ```
   `ToolDef { name, description, input_schema }`, a name of 1 to 64 of `A-Z a-z 0-9 _ -`, as the catalog's tool
   names; `ToolCall { run, tool, input }`, `run` the run's `ActorAddress`; `ToolError::new(message)`. The rustdoc says
   a call may arrive twice (the agent asks again after the door's time limit), so a tool is kept safe to repeat. A
   provider that needs the actors gets the `ActorSystem` when the host builds it inside `App::http`'s closure, which
   hands it the system (round 1, B1).

2. **The route.** `AgentRuns::tools_router(&self, provider: Arc<dyn ToolProvider>, secret: impl Into<String>) ->
   Router`, merged by the host as the transcript's is: `POST /agent-runs/<type>/<key>/mcp`, the key percent-decoded,
   MCP's streamable HTTP of `2025-06-18` (and `2025-03-26`), answered as `application/json`, no session:
   `initialize`, `notifications/initialized`, `ping`, `tools/list` (the provider's tools, all of them: the door lists
   only the run's), `tools/call` (a tool the provider does not have is JSON-RPC `-32602`; `Ok` is a text content of
   the value, a string as it is, other values as JSON, with the value as `structuredContent` when it is an object;
   `Err` is `isError: true` with the error's text); another method `-32601`; `GET` `405`; a body over 4 MiB `413`.
   The route does not use the actor system. Without `with_secrets` it answers every request `503` and logs an error
   when built: it fails closed, and `App::http`'s closure returns a `Router`, not a `Result` (round 1, B1). Not taken:
   `with_tools` before the system exists, which leaves a provider without the actors.

3. **The bearer** (round 1, B2). At each request the route reads `secret` from the `SecretStore`, trimmed of
   whitespace at both ends as the door trims its credential file (a `FolderSecrets` file ends in a newline). A store
   that fails, has no such secret, or holds one under 32 characters after the trim (ADR 0087's least, so an empty or
   weak secret never lets a bare header in) gives `503`, logged with the cause and never the value. Otherwise the
   request needs `Authorization: Bearer <token>` equal to the secret, compared in constant time; anything else is
   `401`. The route is outside `serve`'s token check (ADR 0087), as a host's merged routes are, so this check is its
   boundary: whoever holds the secret can call any of the provider's tools as any run, which the rustdoc says. Not
   taken: a scope of ADR 0087, which a merged route does not get; a token per run, checked against the run's state.

## Tests

In `cicada-agents`, with a test provider and a `FolderSecrets` in a temporary folder whose file ends in a newline:
`initialize`; `tools/list`; a call reaching the provider with the run from the path, a key with `/` percent-encoded
included; a provider's error as `isError`; an unknown tool `-32602`; another method `-32601`; a wrong or missing
bearer `401`; a missing, short or empty secret and a failing store `503`, with the value in no log line; no
`with_secrets` `503`; `GET` `405`; a body over 4 MiB `413`.

## Breakage

- New public items: `ToolProvider`, `ToolDef`, `ToolCall`, `ToolError`, `AgentRuns::tools_router`. No contract moves.
- Handoff: the agents guide, offering the app's tools: the provider, building it in `App::http`'s closure with the
  system, merging `tools_router` outside the host's own sign-in layer (the door cannot sign in), the secret of at
  least 32 characters, and what the secret allows (round 1, N4); the run's side comes with `sandbox-app-tools-run`.

## Design review

Round 1 (`sandbox-app-tools.design.1`, not yet): B1 the provider is given to `tools_router`, built in `App::http`'s
closure with the system, no `with_tools`; B2 the secret trimmed, `503` for a missing, short or failing one, at least 32
characters; B3 the error scenarios (the catalog's go to `sandbox-app-tools-run`). Q1 split, the reviewer's pick, taken:
the catalog, the run's wiring and the door's rule move to `sandbox-app-tools-run`. Notes taken: N2, N3 and N5 there;
N4 in the handoff.

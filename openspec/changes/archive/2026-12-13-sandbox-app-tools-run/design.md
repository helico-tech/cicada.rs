# Design

The app's tools reach a run (ADR 0097, parts 7 and 9). `sandbox-app-tools` brings the provider and the route that
serves it; this change names the app's tools in the catalog and gives a run's door the server `app` at that route, so
`sandbox-door-mcp`'s endpoint and `sandbox-mcp-run`'s wiring (the secret, the key file, the usage and the end) work for
it unchanged. Crates: `cicada-agents`, `cicada-sandbox` (one rule of the door), `cicada-e2e`. Version: the unreleased
one.

## Decisions

1. **The catalog.** `CatalogConfig.app: Option<AppToolsConfig { url, secret: String, tools }>`, a type of its own
   (`sandbox-app-tools`' review 1, N2): `url` `http` or `https` to any host, as it is the app's own node on the host's
   own network, with no user, query or fragment; `secret` required, as it is the route's only check; `tools` at least
   one, `BTreeMap<String, McpToolConfig { marks }>`, with the tool names and marks of a remote server's
   (`sandbox-mcp-catalog`). A spec asks `app/<tool>` in `tools`; the catalog resolves it from this section, with
   `tool.unknown` for a tool it does not list or a catalog without the section. The tools' marks count as a remote
   server's do, each part named `tool app/<tool>`. `Resolved.app: Option<ResolvedServer>` holds them, apart from
   `Resolved.tools`, where the run's check keeps refusing the name `app`; the run's check takes `Resolved.app` with
   this decision's rules, else `tool.invalid`. Not taken: `app` as an entry of `mcp`, which would let `http` into
   the servers that cross the internet.

2. **The door.** The run's door step turns `Resolved.app` into the door's server `app`, at
   `<url>/agent-runs/<type>/<key>/mcp`, the URL's trailing `/` dropped before the join (N3) and the key
   percent-encoded, beside the remote ones; the secret step reads its secret as it reads theirs. The door allows `http`
   to any host for the server named `app` alone; every other server keeps `upstream_base`'s rule. The node is reached
   from the door's egress network. The secret is named twice, in the catalog and to `tools_router`; when the two
   differ the door's `tools/list` of `app` gets `401`, and the door leaves `app` out and logs it (`sandbox-door-mcp`,
   decision 3): the handoff says to pass `config.app.secret` to `tools_router` (N2).

3. **Docker.** In `AgentRunDockerTest`, the test process serves `tools_router` with a test provider (`echo`), and the
   catalog's `app.url` is `http://host.docker.internal:<port>`, which Docker Desktop and OrbStack resolve; the step
   says so where it starts (N5). The fake `claude` lists `app__echo` at the door, calls it and gets its answer, and a
   tool outside the run's list is `-32602`; the run's end counts the call under `app/echo`.

4. **The route's two loose ends** (`sandbox-app-tools`' code review 1, notes 3 and 4, in `cicada-agents`). With a
   secret it cannot use, the route logs its error at most once a minute, not at every request, so requests without a
   bearer cannot flood the log; `tools_router` checks the secret's name by `FolderSecrets`' rule when it is built and
   logs an error for a bad one, as it does without `with_secrets`; the `404` for a key the run type refuses says so,
   not "names no run" (`tools.rs`).

5. **Three loose ends of `sandbox-mcp-run`** (its code review 1, notes 1 to 3). (a) The door's `/mcp` and the route
   (`sandbox-app-tools`) answer a request whose `MCP-Protocol-Version` they do not speak by its method, as if the
   header were absent, not with `400`: the pinned Claude Code asks `2025-11-25` and sends `server/discover` first,
   which then gets `-32601`, and its fallback no longer rests on a `400` a later version may not take. (b) The run's
   bound on the door's inputs, `IN_BYTES`, counts each file as at least 4 KiB, a page of the door's in-memory input
   folder, so inputs that pass the `secret` step also fit at create. (c) A secret, the LLM key's or a server's, that
   is empty after the trim ends the run `notStarted` (`door`) naming it in the `secret` step, not later at the door's
   start.

## Tests

`cicada-agents`: a catalog's `app` section reads from TOML, with `http`; one without a secret or tools, or with a bad
URL, fails to load; `app/<tool>` resolves into `Resolved.app` with its marks counted; an unlisted app tool and a catalog
without the section are `tool.unknown`; the run's check takes an `http` URL in `Resolved.app` and refuses a bad one
(`tool.invalid`); the door's inputs hold the server `app` at the run's path, from a URL with and without a trailing `/`.
The route logs an unusable secret once for many requests within a minute, and a bad secret name when built. The `secret`
step ends `notStarted` for an empty secret and for inputs over `IN_BYTES` by their pages; the route answers
`server/discover` with a version it does not speak by `-32601`. `cicada-sandbox`: a door file with `app` over `http` to
a non-loopback host parses, another server over it does not; the door answers a request with a version it does not speak
by its method. E2E as decision 3.

## Breakage

- New public items: `AppToolsConfig`, `CatalogConfig.app`, `Resolved.app`. The contract snapshots are recorded again.
- Images: a door image older than this change refuses the `app` server over `http` (exit 2), so the run fails
  (`door`); the door and agent images are rebuilt with the release.
- Handoff: the agents guide (the catalog's `app` section, the same secret to `tools_router`, the tools as the agent
  sees them, `mcp__door__app__<tool>`); operations (the node's route reachable from the egress network, the secret on
  every node, the route behind the host's own TLS where it crosses machines); `e2e/README.md` (the step needs
  `host.docker.internal`).

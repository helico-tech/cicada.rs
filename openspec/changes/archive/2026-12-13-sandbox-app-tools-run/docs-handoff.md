# Docs handoff for sandbox-app-tools-run

Version: 0.37.0, unreleased. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

The app's own tools reach a run (ADR 0097, parts 7 and 9). The catalog gains an `app` section, `AppToolsConfig`
(`CatalogConfig.app`): the URL of the node that serves `AgentRuns::tools_router`, `http` or `https` to any host, the
secret's name, required, and the tools a run may ask for, each with its marks. A spec asks for one as `app/<tool>` in
its `tools`; the catalog resolves it into `Resolved.app`, a `ResolvedServer` named `app`, and counts its marks as
`tool app/<tool>`. A tool the section does not list, or a catalog without the section, is `tool.unknown`; a host
policy's bad app tools are `tool.invalid`. The run gives its door the server `app` at
`<url>/agent-runs/<R::TYPE>/<key>/mcp`, the run's own route; the agent sees the tools as `mcp__door__app__<tool>`, and
the end counts their calls under `app/<tool>` (`RunEnd.mcp`). The door takes plain HTTP to any host for `app` alone.

Loose ends of the earlier changes, all in the same unreleased 0.37.0:

- The door's `/mcp` and the route answer a request whose `MCP-Protocol-Version` they do not speak by its method, as
  if the header were absent, not `400`. The pinned Claude Code's first request, `server/discover` asking
  `2025-11-25`, now gets `-32601`, and it goes on to `initialize`.
- The route logs an unusable secret at most once a minute; `tools_router` logs an error when built for a secret's
  name that `FolderSecrets` would refuse; its `404` for a refused key says "the key is not one the run type … takes".
- The run's `secret` step counts the door's input files in whole 4 KiB pages against the 1 MiB of its `/in`, and ends
  the run `notStarted` (`door`) for a secret, the LLM key's or a server's, that is empty once trimmed.

Proven by the app tests of `crates/cicada-agents/tests/mcp.rs`; `a_host_policys_bad_app_section_is_refused_with_the_cause`,
`the_door_gets_the_apps_server_at_the_runs_route`,
`door_inputs_over_their_bound_by_their_pages_end_the_run_before_its_pools` and
`an_empty_secret_ends_the_run_before_its_pools` in `crates/cicada-agents/tests/run.rs`; the new tests of
`crates/cicada-agents/tests/app_tools.rs`; `only_the_app_may_be_plain_http_to_any_host` in
`crates/cicada-sandbox/src/door/mcp.rs`; `no_token_is_401_and_the_endpoint_is_mcp_only` in
`crates/cicada-sandbox/tests/mcp.rs`; the rustdoc example of `AppToolsConfig`; and the step
`the_apps_tools_go_through_its_doors_mcp` of `AgentRunDockerTest`.

## 1. The app's tools in the catalog

**Where.** `docs/guide/agents.md`, `The run spec and its catalog` (or the section that covers a run's MCP tools).
**Text.** The catalog's `app` section names the app's own tools: the URL of the node the host merges
`AgentRuns::tools_router` into, the name of the route's secret, and the tools with their marks. A spec asks for one as
`app/<tool>`, as for an MCP server's tool. The agent sees it as `mcp__door__app__<tool>` and calls it through its
door; the end counts the calls under `app/<tool>`. A TOML example, as in the rustdoc example of `AppToolsConfig` in
`crates/cicada-agents/src/mcp.rs`:

```toml
[app]
url = "http://factory-node:8080"
secret = "app-tools"
[app.tools]
lookup = { marks = ["private"] }
```

and the host side, with the same secret's name:

```rust
// Inside `App::http`'s closure, outside the host's sign-in layer.
router.merge(runs.tools_router(Arc::new(Orders::new(system)), "app-tools"))
```

**Caveats.** Name the same secret in the catalog and in `tools_router`: when the two differ, the door's `tools/list`
of `app` gets `401`, the door leaves `app` out and logs it, and the run goes on without the app's tools. The URL may
be plain `http`, as it is the app's own node; use `https` where it crosses machines. Mark each tool as the host knows
it: a tool that reads private data `private`, one that changes things outside the run `exit`. The URL's trailing `/`
is dropped, and a path in it is kept: `http://node/base` gives `http://node/base/agent-runs/<type>/<key>/mcp`.

## 2. Reaching the route from the door

**Where.** `docs/operations.md`, the section that covers agent runs' doors and their egress network (or
`Containers and Docker placement`).
**Text.** A run's door reaches the app's route from the LLM section's egress network. The node's URL in the catalog's
`app` section must resolve and connect from that network, on every node that hosts the doors. The route's secret goes
into the secret store of every node that hosts the runs or the doors, and to `tools_router` on every node that serves
the route. Where the door and the node are on different machines, put the route behind the host's own TLS and name it
`https` in the catalog.
**Caveats.** The route does not look the run up: whoever holds the secret can call any of the app's tools as any run.
An unusable secret makes the route answer `503`, logged at most once a minute.

## 3. The images

**Where.** `docs/how-to/upgrading.md`, the 0.37.0 notes on the agent and door images.
**Text.** Rebuild the door image with 0.37.0's app tools: an older door refuses the server `app` over plain HTTP and
exits 2, so a run with app tools ends `failed` (`door`).

## 4. The E2E step

**Where.** `e2e/README.md`, the `AgentRunDockerTest` paragraph.
**Text.** A Claude Code run of the fake whose catalog's app section names the route the test process serves on its
loopback at `http://host.docker.internal:<port>`, with a provider of `echo` and `other`: the fake sees only `app__echo`,
gets its answer with the run's address, and `-32602` for `app__other`, which never reaches the app, and the end counts
the call under `app/echo`. The step needs a Docker that gives containers the name `host.docker.internal` for the host
(Docker Desktop, OrbStack): on a Docker without it, such as Linux's Docker Engine, the step fails, as the door cannot
reach the route.

## Blocking

None.

## Status

Proposed text for every section above; no protected file was edited; no prose is written yet. Checks on the
branch: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo clippy -p
cicada-agents -p cicada-sandbox -p cicada-e2e --all-targets --all-features -- -D warnings`; `cargo test --workspace`
with PostgreSQL, 5243 passed, 0 failed; `bash scripts/ci/feature-builds.sh`; `openspec validate sandbox-app-tools-run
--strict`. `AgentRunDockerTest` on OrbStack, twice: `the_apps_tools_go_through_its_doors_mcp` passed both times; each
run had one other step fail by a door whose end did not come within 2 minutes (`usage.json` missing), once
`a_runs_egress_passes_a_listed_host_only`, once `a_runs_tools_go_through_its_doors_mcp`; the same class on `main`
(74001751) failed the same way in `a_runs_egress_passes_a_listed_host_only`, so the flake predates this change.

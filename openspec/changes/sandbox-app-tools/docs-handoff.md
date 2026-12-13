# Docs handoff for sandbox-app-tools

Version: 0.37.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

An app can offer its agents tools of its own. A host implements `ToolProvider` and merges the router of
`AgentRuns::tools_router`, which serves the provider's tools as MCP over HTTP, one run at a time, behind a secret. The
run's door reaches that route as one more MCP server, named `app`; the catalog's `app` section and the run's wiring
come with `sandbox-app-tools-run`. Until it lands, the route works but no run's door calls it.

Public items, all in `cicada-agents`:

- `ToolProvider` (`#[async_trait]`, `Send + Sync + 'static`): `fn tools(&self) -> Vec<ToolDef>` and
  `async fn call(&self, call: ToolCall) -> Result<Value, ToolError>`.
- `ToolDef::new(name, description, input_schema) -> Result<ToolDef, String>`: the name is 1 to 64 of
  `A-Z a-z 0-9 _ -`, as the catalog's tool names; getters `name()`, `description()`, `input_schema()`.
- `ToolCall` (`run: ActorAddress`, `tool`, `input`), with `new(run, tool, input)` for a provider's tests. `input` is
  the call's `arguments` as the agent gave them, unchecked against the schema, `{}` without them.
- `ToolError::new(message)`, with `message()`, `Display` and `Error`.
- `AgentRuns::tools_router(&self, provider: Arc<dyn ToolProvider>, secret: impl Into<String>) -> axum::Router`.

Proven by `crates/cicada-agents/tests/app_tools.rs` (`a_bad_tool_name_is_refused`,
`initialize_answers_the_version_asked_or_its_own`, `tools_list_gives_all_of_the_providers_tools`,
`a_call_reaches_the_provider_with_the_run_from_the_path`, `a_providers_error_is_a_tool_error`,
`an_unknown_tool_and_another_method_are_json_rpc_errors`, `a_get_a_big_body_and_bad_requests_are_refused`,
`a_wrong_or_missing_bearer_is_401_and_calls_nothing`, `no_usable_secret_is_503_logged_without_the_value`,
`without_a_secret_store_every_request_is_503_logged_when_built`), and by the rustdoc examples of `ToolProvider` and
`AgentRuns::tools_router`. No contract moves; no guarantee row changes; no doctest of the guides breaks.

## 1. Offering the app's tools, for the agents guide

**Where.** `docs/guide/agents.md`, a new subsection beside the MCP servers' text in `The run spec and its catalog`, or
after the transcript's router (whichever the guide's order suits): `The app's own tools`.

**Text.** The substance:

- An app offers its agents tools of its own with a `ToolProvider`: `tools()` lists each `ToolDef` (name, description,
  input schema), and `call` runs one, given a `ToolCall` with the run's address, the tool's name and its input. A
  value is the tool's answer; a `ToolError` reaches the agent as the tool's error, with its text. The provider runs on
  the app's node, behind the door: the agent sees only the tools' definitions and their answers.
- A call may arrive twice: the door gives each call a time limit, and the agent may ask again while the first still
  runs. Keep each tool safe to repeat, for instance by naming what it changes after the run and its input.
- A provider that needs the actors gets the system by being built in `App::http`'s closure, which hands it the
  system: `.http(move |router, system| router.merge(runs.tools_router(Arc::new(Orders::new(system)), "app-tools")))`.
- Merge `tools_router` outside the host's own sign-in layer: the door cannot sign in to it. The route's own auth is
  the secret: give `AgentRuns::with_secrets` a store first, and put in it a secret of at least 32 characters under
  the name given to `tools_router`, such as `openssl rand -hex 32` in a file of `FolderSecrets`. The route reads it
  at each request and trims it at both ends, so a file ending in a newline works, and a change of the file takes
  effect at the next request.
- What the secret allows: whoever holds it can call any of the provider's tools as any run, by naming the run in the
  path. Give it only to the nodes that host the runs.
- Failures an operator sees: a store that fails, has no such secret, or holds one under 32 characters gives `503` and
  an error in the node's log naming the cause, never the value; without `with_secrets` every request is `503` and the
  error is logged once, when the router is built. A missing or wrong bearer is `401`.

A Rust example: the rustdoc example of `ToolProvider` (in `crates/cicada-agents/src/tools.rs`) and that of
`AgentRuns::tools_router` (in `crates/cicada-agents/src/run.rs`) compile; a guide block can take either. The wire,
for readers who call the route themselves: `POST /agent-runs/<type>/<key>/mcp`, MCP `2025-06-18` and `2025-03-26`,
JSON only, no session; `tools/list` gives all of the provider's tools (the door lists only the run's); an unknown tool
is JSON-RPC `-32602`, another method `-32601`, `GET` `405`, a body over 4 MiB `413`. A key the run type refuses is
`404`: one that is not UTF-8 once decoded, is empty, or is `.` or `..` (the rules of `ActorAddress::of`); the route
looks no run up, so any other key is taken.

**Caveats.** The run's side (the catalog's `app` section, and the door given the route's URL and secret) comes with
`sandbox-app-tools-run`: until then no run calls the route. The route does not check that the run exists or is
running. Write the guide's text on the run's side once that change has landed.

## Blocking

None.

## Status

Built on `main` at `778b4f43` (Ready sandbox-app-tools and sandbox-app-tools-run). Checks run: `cargo fmt --all
--check`; `cargo clippy -p cicada-agents --all-targets --all-features -- -D warnings`; `cargo test -p cicada-agents
--all-features` (186 passed, 0 failed); `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents --no-deps`;
`bash scripts/ci/feature-builds.sh`; `openspec validate sandbox-app-tools --strict`. All passed. All text above is
proposed; no protected prose was written.

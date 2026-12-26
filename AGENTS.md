# Cicada for Rust — agent guide

Durable actors on a shared SQL store, in Rust. [docs/README.md](docs/README.md) is the documentation entry point;
[docs/agents.md](docs/agents.md) routes agents using Cicada in another project to their resolved version's sources.
For behavior changes, read [docs/architecture.md](docs/architecture.md) first, then the relevant
[ADRs](docs/adr/README.md). User tasks belong in the layer guides: [core](docs/guide/core.md),
[HTTP](docs/guide/http.md), [app](docs/guide/app.md) and [actors](docs/guide/actors.md).
Use [Design with actors](docs/guide/design.md) to choose actors, ownership and protocols.
[Operations](docs/operations.md) covers running nodes; [upgrading](docs/how-to/upgrading.md) and
[releasing](docs/how-to/releasing.md) have their own procedures.

## Build and test

```sh
python3 scripts/gate.py run            # committed HEAD: record checks (PostgreSQL required)
python3 scripts/gate.py run --e2e      # with Docker E2E: the work loop's one gate per batch (ADR 0083)
python3 scripts/backlog.py             # the task list: what is done, in work and next (ADR 0109)
python3 scripts/gate.py status         # evidence for HEAD and what a push needs
python3 -m unittest discover -s scripts -p 'test_*.py'   # script tests, including the gate
cargo build --workspace
cargo test --workspace                 # unit, runtime, SQLite, HTTP, doctest and docs tests; every feature of cicada and cicada-app on
cargo test -p cicada-examples --doc    # only the Rust blocks of README.md, the guides, docs/operations.md and the upgrade guide
cargo test -p cicada-examples --test docs   # the table of guarantees and the links between the Markdown files
cargo test -p cicada-examples --test skill  # consumer skills: versions, routes, design/review structure, resolver and packaging (python3 3.11+)
cargo test -p cicada-core --test fixtures   # fixed portable expectations in fixtures/; no update variable (ADR 0047)
cargo test -p cicada-actors --test flow_cases   # every case of fixtures/flows.json through the flow engine; no update variable
cargo test -p cicada-conformance --test app_worker   # the App worker (cicada-conformance-app worker --server) through every scenario of the referee, ~11 s
node --test examples/tests/websocket_session_client.test.mjs   # the example browser client (Node 26+)
bash scripts/ci/typescript.sh          # the TypeScript package as the gate checks it: npm ci, types, tests (the live ones against a sample node) and the referee (Node 26+, network)
npm ci --prefix typescript             # once; then, in typescript/: npm run check, npm test
npm run gen --prefix typescript        # rewrites typescript/src/wire.gen.ts after a change of docs/openapi.json, and actors.gen.ts after one of docs/reference/contracts
cargo clippy --workspace --all-targets
cargo fmt --all                        # rustfmt.toml: 120 columns; the gate checks it
cargo deny check advisories           # RustSec advisories in Cargo.lock; deny.toml lists accepted ones
cargo check -p cicada-core [--no-default-features | --features sqlite|postgres|testing]   # the gate builds the core with each feature alone
cargo check -p cicada --features <part>   # and what a project depends on, with each of its parts alone (ADR 0123)
cargo check -p cicada-app [--features sqlite|postgres|tui]   # the gate builds the app layer the same way
cargo test -p cicada-app               # the crate alone: without the terminal UI, and without the check of docs/reference/cli.md
CICADA_UPDATE_CLI=true cargo test --workspace         # rewrites docs/reference/cli.md (or -p cicada-app --features tui) and server.md (or -p cicada-server)
CICADA_UPDATE_CONTRACTS=true cargo test --workspace   # rewrites contract snapshots that differ, and docs/reference/contracts
CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features   # rewrites docs/openapi.json, the merged document of every crate's routes (ADR 0125); then npm run gen
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada-core   # with the PostgreSQL tests
PROPTEST_CASES=100000 cargo test -p cicada-core --lib tests::fuzz   # a long randomised run; a short one is part of cargo test
CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture   # E2E and fault tests in Docker, ~8 min; see e2e/README.md
```

PostgreSQL for tests: `docker compose up -d postgres` (port 55432). Tests that need it are skipped when
`CICADA_PG_URL` is unset.

Full gate checks require PostgreSQL: `CICADA_GATE_PG_URL` defaults to the compose URL above. The gate checks the exact committed
tree in its owned worktree. Once installed, the pre-push hook requires evidence for every pushed main tip, including
docs. Builders run no gate, only the checks of what they touch; the work loop gates each batch once (ADR 0083). See
[local checks](docs/how-to/releasing.md#local-checks-and-the-pre-push-gate); automatic Actions are disabled.
Full checks also require Node 26 or later as `node` on PATH for `client-tests` and `typescript`; `typescript` runs
`npm ci`, which needs the network. The script tests, which the docs checks run too, build that package with `npm`.
The `advisories` check needs `cargo-deny` 0.20.2 and network access; see the release guide for installation.

## Map

| Path | What |
| --- | --- |
| `crates/cicada` | What a project depends on (ADR 0123), without code of its own: the core at its root and the other library crates as modules behind features; `tests/openapi.rs`, the test of `docs/openapi.json`, and `tests/scopes.rs`, what a token of each scope reaches on every described route (ADR 0126), as only this crate can depend on every crate with routes. No crate of `crates/` depends on it but as a dev-dependency of the core; there `cicada` in a `Cargo.toml` is `cicada-core` |
| `crates/cicada-core` | Core: `address`, `message`, `actor` (the `Actor` trait), `turn`, `watch` (`WatchTarget`, the notifications `Failed` and `Stopped`, the `FailureCause` of a `Failed`, the check of a watcher), `observer` (`TurnObserver`), `projection` (`Projection`, `Rows`, `SourceActor`, `DeclaredProjection`, the reads and counts of `RowsQuery` in `read.rs`, the hints in `changes.rs`, the runner and `Work` in `runner.rs`; ADR 0102 and 0124), `runtime` (node, `Worker` and its `TurnSource`, executor, the claim limit; `actor_api`, the traits `ActorCalls` and `ActorApi`; `wait`, hidden: the polling that the waits of `ActorSystem`, `ActorClient` and `FlowHandle` share), `store` (`Store`, the private `Backend` trait, model, support; `sqlite` and `postgres` behind their features), `testing` (feature `testing`: in-memory store, clocks, `TestActors`), `contract`, `schema`, `retry`, `retention`, `task` (private: a task that ends with its handle), `time`, `api` (HTTP wire model; `leases`, the bodies of the remote turn routes; `flows`, those of the flow routes, ADR 0122), `tests` (the conformance suite, the store, fuzz and runtime tests that need the private trait; the runtime tests of projections in `src/tests/runtime/projections.rs`, `projection_types.rs` and `projection_changes.rs`, the reads on every store in `src/tests/projection_reads.rs`) |
| `crates/cicada-macros` | The attributes `actor_ref`, `message` and `state` (ADR 0120), which the core re-exports behind its default feature `macros`; `expand`, what they write and refuse; `tests/actor.rs`, an actor in a crate without `serde` and `schemars`; `tests/refused/`, the mistakes with their messages (`TRYBUILD=overwrite` rewrites them); the comparison with the types written by hand is in `crates/cicada-core/tests/macros.rs` |
| `crates/cicada-test` | Exports `TestActors`, the clocks, `claim_and_abandon` and `Probe`, a fake actor that records and answers; contract snapshots and state samples |
| `crates/cicada-axum` | HTTP API routers; `routes`, each route with its description and its token scopes; `document`, `ApiRoutes` (a router with its OpenAPI document) and the merge of such documents (ADR 0125); `scopes`, `RouteScopes`, the scopes of the routes read from their document; `support`, hidden: what the flow routes of `cicada-actors` share with them |
| `crates/cicada-client` | Typed HTTP client; `turns`, its `TurnSource` for a worker over HTTP; `actor_api`, its `ActorCalls` and the `HttpActorApi` of a worker; `flows`, the calls of the flow routes |
| `crates/cicada-app` | `App`: a set of actors as a binary with `dev` (a node for one developer, ADR 0114), `serve`, `worker`, the operator commands and the host's own commands (`command`, `settings`, `node`; the command line `cli`, `operator` with `operator/flow_runs.rs` for the commands of flow runs, `tree` for `get tree`, `web_check`, the check of a node without tokens (ADR 0112), `config`, `output`, and `tui` behind its feature; `cli_reference`, the test of `docs/reference/cli.md`); the binary `cicada` |
| `crates/cicada-server` | The stock server (ADR 0108): the binary `cicada-server`, an `App` with the ready-made actors and the container job, for teams that write no Rust; `settings`, its own variables; `reference`, the test of `docs/reference/server.md`; `tests/server.rs`, the binary as a user starts it, with the test that pins what a request to `cicada.container` can ask for and the one that compares the guide's table of types |
| `crates/cicada-otel` | The telemetry observer |
| `crates/cicada-actors` | The ready-made actors (layer 3): `supervisor`, `dead_letters`, `topic`, `scheduler`, `rate_limiter`, `debouncer`, `batcher`, `permits`, `placement`, `job_graph`, `heartbeat_watch`, `node_down`, `event`; `flow`, durable flows under a host's type name (`flow/handle.rs`, the `FlowHandle` that awaits, signals, cancels and retries a run from a node or a client; `flow/routes.rs`, behind the feature `http`: `flow_routes`, the routes of flow runs with their OpenAPI document, ADR 0122; `flow/list.rs`, those of the list and its counts, ADR 0128; `flow/pools.rs`, the steps that take and give back a permit or a place; a test flow's contract in `tests/contracts`; the shared cases of the engine, `fixtures/flows.json`, run by `tests/flow_cases.rs`); `flow_runs` (`FlowRuns`, the projection `cicada.flow-runs` of every flow, with `FlowRunRow`, `FlowRunStatus` and `FlowRunPhase`; its row's schema pinned in `tests/contracts/cicada.flow-runs.json`, checked in `tests/wire_formats.rs`); `StoredMessage` and `Schedule`; their contracts are checked against `docs/reference/contracts` in `tests/wire_formats.rs` |
| `crates/cicada-containers` | The container runtime (ADR 0056): the `ContainerRuntime` trait, its types and `ContainerError`; `DockerRuntime` behind `docker` (`docker/map.rs`, its pure mappings; `docker/auth.rs`, registry logins); `FakeRuntime` behind `testing`; the container actor (`actor`, ADR 0057; a job's own networks and stored inputs), with a test job's contract in `tests/contracts`; `run`, the one-call description `Run` and the ready-made job `cicada.container` (`GenericJob`, `ContainerActor::generic`), its contract checked against `docs/reference/contracts` in `tests/run.rs`; `calls`, `ContainerSteps` (`step.container`) and `Containers` for host code (ADR 0116); `outputs`, the host's `OutputStore` with `FolderOutputStore` (`outputs/folder.rs`), `ObjectOutputStore` (`outputs/objects.rs`) behind `objects`, `objects-aws` and `objects-azure`, and `MemoryOutputStore` and `check_output_store` behind `testing`; `archive`, the `LogArchiver` that keeps container logs in it; `store_log`, the copy of a log into the store up to its cap, shared by the actor and the archiver (ADR 0110); `orphans`, the `OrphanWatch` that reports labelled containers without their actor; no other library crate depends on it but `cicada-agents`, and `cicada` behind a feature |
| `crates/cicada-conformance` | The referee of a worker over HTTP (ADR 0089): the binaries `cicada-conformance` (the referee) and `cicada-conformance-app` (the reference worker, an `App` hosting the conformance app); `server` (the per-scenario server and its record), `launcher` (`Launcher`, `CommandLauncher`), `scenario` (running and the shared readings), `scenarios` (normal and faults, each with its judge), `report` (format 1), `app` (hidden: the conformance app in Rust, its actor and start-up steps); `tests/app_worker.rs` runs `cicada-conformance-app worker --server` through every scenario in a cleared environment |
| `crates/cicada-sandbox` | The agent sandbox's runner (ADR 0097), with no Cicada crate in it: `event` (`AgentEvent`, its kinds `EventBody` with `Unknown`, `Usage`, `Draft`, `Sequence`, `EventSink`, `Recorder`), `harness` (the `Harness` trait, `RunContext`, `HarnessEnd`, and the process loop the harnesses share, which kills the program's process group on Unix), `command` (the `Command` harness), `claude_code` (`ClaudeCode` and `ClaudeCodeParser` of Claude Code's `stream-json`), `error` (`HarnessError`); `run_file` (`RunFile`, `/in/run.json`, `Changes`, `DoorAccess`, and `RunnerEnd` with `Outcome`, `ChangesEnd` and `PatchState`, `/out/end.json`); `runner` (Unix: `cicada-sandbox run`, the checkout in a cleared git environment, the step of the changes, Claude Code's config, the capped stdout and the transcript, the session copy, the result check and the stop); `changes` (private: the runner's git in a cleared environment and a process group of its own; the step that builds the patch); `mcp` (`cicada-sandbox mcp`, Claude Code's local MCP server with `submit_result`, `report_progress` and `add_artifact`); `ready` (the runner's wait for its door's `GET /ready`); `door` (`cicada-sandbox door`, the run's door: `DoorFile` and `Price`, `/in/door.json`; `usage` with `DoorUsage`, `ModelUsage`, `EgressUsage` and `McpToolUsage`, `/out/usage.json`; `egress` (`EgressHost` and its rule; the allowed addresses behind the feature `door`); `mcp` (`McpServer` and its rule); behind the default feature `door`, `Door`, `serve` and `serve_all`, with `rules`, what passes, `count`, an answer's counters and the run's ledger, `proxy`, the `CONNECT` proxy and its tunnels, `tools`, the MCP endpoint and its sessions with the remote servers, and `server`); `schema` (the output schema's validator and the check on a large stack, shared by the runner and `submit_result`); `src/main.rs`, the binary, behind the default feature `cli`; `tests/runner.rs`, the binary through every scenario; `tests/door.rs`, the door before a fake upstream and as a binary; `tests/egress.rs`, the proxy before a local echo server; `tests/mcp.rs`, the MCP endpoint before fake MCP servers; `tests/recordings`, recorded Claude Code streams with a note on how they were made |
| `crates/cicada-agents` | The agent run (ADR 0097): `spec` (`RunSpec` and its own check), `policy` (`RunPolicy`, `PolicyError`, `Refusal` with the list of rules, `Author`, `Resolved` and its parts, `Limits`, `Pull`, `MountKind`), `catalog` (`Catalog`, the ready-made policy, and its `CatalogConfig`), `run` (`Runs`, `AgentRuns`, the flow `AgentRun`), `container` (the container job `AgentContainer`, `RunNetwork`), `door` (the door's container job `DoorContainer` and `DoorRequest`, ADR 0097 part 7), `secret` (`SecretStore`, `Secret`, `FolderSecrets`), `llm` (`DoorConfig`, `LlmConfig`, `ModelPrices`, `LlmBudget`, `DoorLimits`, `ServerToolConfig`, `ResolvedLlm`), `egress` (`EgressProfile`, `EgressEntry`, `ResolvedEgress`, `Mark`, `Marks`: the trifecta rule), `mcp` (`McpServerConfig`, `McpToolConfig`, `AppToolsConfig`, `ResolvedServer`), `inputs` (stored inputs and the run's record `/cicada/run.json`, ADR 0104), `usage` (what the door counted: `LlmUsage`, `RunEgress`, `RunMcp`), `tools` (`ToolProvider`, `ToolDef`, `ToolCall`, `ToolError`, the route of `AgentRuns::tools_router`), `actor_tools` (`ActorTools`, `ToolReply`, the inbox `cicada.tool-inbox` with `ToolInboxActor`), `end` (`RunEnd`, `RunChanges`, `PatchState` and how a run ended), `transcript` (`Transcript`, `TranscriptLine`, `TranscriptError`, `MAX_FOLLOWS`, `MAX_TRANSCRIPT_BYTES`: a run's transcript; ADR 0103), `route` (the transcript's router, `AgentRuns::transcript_router`); `tests/run.rs`, with a test host's contracts in `tests/contracts`; `tests/transcript.rs`, the transcript and its route; `tests/llm.rs`, `tests/egress.rs`, `tests/server_tools.rs`, `tests/mcp.rs` and `tests/secret.rs`, the catalog's sections and the store; `tests/app_tools.rs`, the tools route; `tests/actor_tools.rs`, `ActorTools` and the inbox's contract against `docs/reference/contracts`; depends on `cicada-actors`, `cicada-containers`, `cicada-sandbox` (without its `cli` and `door` features) and `axum` |
| `images/agent/` | The agent image (ADR 0097): `Dockerfile` with the targets `sandbox` (the static `cicada-sandbox` alone, `FROM scratch`), `command`, `claude-code` (Claude Code pinned) and `door` (the run's door on Alpine, listening on `door:8080`), built from the repository root; run by the E2E class `AgentRunDockerTest` |
| `images/server/` | The image of the stock server: `Dockerfile`, built from the repository root; `compose.yml`, on SQLite or with PostgreSQL, without tokens on `127.0.0.1`; `compose.docker.yml`, which adds the Docker socket; run by the E2E class `StockServerDockerTest` |
| `typescript/` | The npm package `@helico-tech/cicada` (ADR 0108), in the workspace's version: `src/wire.gen.ts`, the wire types generated from `docs/openapi.json` by `gen.mjs` (`npm run gen`), and `src/wire.ts`, which adds names for the parameters of the routes; `src/index.ts`, the exports, with those types as `wire` and the `version` of `src/version.ts`; `src/actors.ts`, the entry `@helico-tech/cicada/actors`: the typed references of the ready-made actors under their Rust names, from `src/actors.gen.ts`, which `gen.mjs` writes from `docs/reference/contracts` (ADR 0129); `src/client.ts`, the client `Cicada`, on `http.ts` (requests, time limits), `wait.ts` (the wait of `waitOutcome`, `waitState` and `FlowRun.result`), `errors.ts`, `json.ts` (large integers), `address.ts` (`ActorRef`, `FlowRef`), `flows.ts` (`FlowRun`, the handle `cicada.flow(flow, key)` of a flow run over the routes of `/flows`, and `cicada.flows`, their list, counts and types), `send.ts` (the options of a send and a create, shared with a turn), `duration.ts` and `events.ts` (the change streams of actors and of projections), `groups.ts` (`cicada.nodes`, `workers`, `turns`, `projections` and `watches`); `src/cli.ts`, the command `cicada-ts`, on `gen.ts` (the file of typed references, from contracts) and `schema.ts` (JSON Schema to TypeScript); `src/worker/`, the entry `@helico-tech/cicada/worker`: `t.ts` (the schema builder `t`), `actor.ts` (`defineActor`, `Turn` and its effects), `notifications.ts` (`Failed` and `Stopped` with the schemas of Rust), `worker.ts` (`Worker`, the lease loop), `source.ts` (`TurnSource`, `HttpTurnSource`), `leases.ts` (the lease bodies and their readers) and `canonical.ts` (canonical JSON, contract hashes, child keys); `src/flow/`, the entry `@helico-tech/cicada/flow`: `index.ts` (`defineFlow`), `step.ts` (the types of the steps, `StepError`), `play.ts` (one turn of the code of a flow over its journal), `engine.ts` (what a message does to a run, and the grant it gives back to a pool), `containers.ts` and `pools.ts` (the container step, the permit and place steps, their types and the messages they send, as those of Rust), `state.ts` and `contract.ts` (the state and the messages with the schemas of Rust) and `time.ts`; `src/testing.ts`, the entry `@helico-tech/cicada/testing` with `testTurn`, `testFlow` (`testing-flow.ts`: a flow on scripted steps and a clock of the test, over the engine) and `startDevNode` (`testing-node.ts`: `cicada-server dev` from a test, found by `CICADA_SERVER_BIN`; `scripts/ci/typescript.sh` builds it); `conformance/main.ts`, the conformance app, which `scripts/ci/typescript.sh` runs through the referee; `examples/quickstart/`, the quickstart (an actor, a flow, a worker and a script, with its README; type-checked by `npm run check`, and as a packed project by `package.test.ts`; run against the stock server by the E2E class `TypeScriptFlowDockerTest`); `test/`, run by Node without a build: `testing-flow.test.ts` and `testing-node.test.ts`, the testing kit; every case of `fixtures/` (`fixtures.test.ts`; those of `flows.json` in `flow-cases.test.ts`), what these cases of flows leave out (`flow.test.ts`, on the run without a node in `run.ts`, which also writes `written-by-typescript.json` of the state samples with `CICADA_UPDATE_STATES`), the types of the steps (`flow-types.test.ts`), the container and pool steps against a fake node (`flow-pools.test.ts`, with the messages of the Rust steps in `rust-steps.json`), the worker on a fake source and mocked time (`worker.test.ts`), every builder of `t` (`t.test.ts`), `testTurn` and the calls of a turn (`testing.test.ts`), the client on a fake `fetch` (`fake.ts`; the flow runs in `flow-run.test.ts`), the routes of `docs/openapi.json` against the client (`routes.test.ts`), the types of references, the generator with its kept output `test/contracts.gen.ts`, the drift of the wire types, the version, and the packed package with the guide's TypeScript blocks in a project of its own; `test/live.test.ts`, skipped without `CICADA_SERVER`, the URL of a sample node, which `scripts/ci/typescript.sh` starts, with a worker in a process of its own that it kills (`flow-worker.ts`); `flow-mistakes.ts`, the process in which `flow.test.ts` shows that a mistake in a flow does not end its worker; `dist/`, built when it is packed and never committed |
| `examples/`, `sample-service/` | Worked examples, the doctests of the README, the tutorial and the guides (`src/lib.rs`, `build.rs`) and the checks of the docs (`tests/docs.rs`); the quickstart, `examples/quickstart.rs`, which the README and `docs/tutorial.md` show, with its drift check `tests/quickstart.rs`; a runnable node. The examples depend on `crates/cicada`, as a project does |
| `examples/one-line/`, `examples/crate-per-line/` | One program with an actor, a flow and the container job, on the one line `cicada` and on a line per crate: their `Cargo.toml` is the test, so it gets no other line (ADR 0123) |
| `fixtures/` | Portable test data for other implementations (ADR 0047): canonical JSON, contract hashes, lease bodies, status classification, the worker rules with the conformance app, and one-turn cases of the flow engine (`flows.json`, described in `docs/flow-cases.md`); fixed, reviewed and checked by `crates/cicada-core/tests/fixtures.rs`, the flow cases by `crates/cicada-actors/tests/flow_cases.rs` |
| `e2e/` | End-to-end and fault tests against sample nodes in Docker; `typescript/worker.ts`, the TypeScript worker of the class `TypeScriptFlowDockerTest` |
| `docs/` | `architecture.md`; `guarantees.md`, the tests behind each guarantee; `flow-cases.md`, the form of `fixtures/flows.json`; `guide/`, the layer and actor-design guides; `operations.md`; `reference/`, the generated help of the command line (`cli.md`) and of the stock server (`server.md`) and the contracts of the ready-made actors (`contracts/`); `openapi.json`; `adr/` and its index `adr/README.md` |
| `backlog/` | The task list (ADR 0109): `tasks.json`, the tasks in order with their status; `briefs/`, one brief per task: the problem, the change, when it is done and how to check it; `progress.md`, the owner's direction and the notes of the work loop |
| `skills/cicada/` | The consumer implementation skill (ADR 0041): `SKILL.md`, which routes a consumer's agent into the resolved source, and its read-only resolver `scripts/cicada_source.py`; checked by `examples/tests/skill.rs` with the Python tests in `examples/tests/skill/` |
| `skills/actor-design/` | The consumer design/review skill (ADR 0051): a step-by-step design interview and a review of existing systems using the resolved guide; `assets/design-template.md` for saved designs and a review-report skeleton in `SKILL.md`; uses the sibling `cicada` resolver and is checked by the skill tests |
| `scripts/` | `gate.py`, local check evidence, pre-push and release (ADR 0046); `gate-policy.json` and `ci/`, its checks; `docker_memory.py`, the check for free memory in Docker before the E2E suite; `release-check.sh`; `package-skill.py`, `package-fixtures.py` and `package-typescript.py`, the release archives, with shared helpers in `release_archive.py`; `backlog.py`, the state of the task list and what may start next |
| `.claude/` | The work loop (ADR 0109): `skills/work`, the loop itself; `agents/builder.md` and `agents/reviewer.md`, the two subagents it starts |

## Rules

- **Docs go with the change.** Whoever changes behaviour updates its guide, the README and this file in the same
  commit, and the reviewer checks that prose against the code
  ([ADR 0109](docs/adr/0109-work-is-a-task-list-in-the-repository.md)). Write by the
  [writing standard](docs/maintaining/writing.md). A change to the documentation alone lands after its checks,
  without a version bump, a release or a tag.
- [docs/architecture.md](docs/architecture.md) is the reference for behaviour. This repo has no contract with the
  Kotlin implementation (ADR 0008). A change to a guarantee or a wire format needs an ADR; a schema change is an
  appended migration.
- Tests for runtime behaviour run on virtual time: `#[tokio::test(start_paused = true)]` with `TestActors`.
- Store backends must pass the conformance suite (`crates/cicada-core/src/tests/conformance`). The backend trait is
  private to the core (ADR 0018): a test that calls it lives in `crates/cicada-core/src/tests`, one that needs only the
  public API in a `tests/` folder.
- Releases are tags on `main`, published by the work loop with `python3 scripts/gate.py release vX.Y.Z` on the
  owner's yes; [the release procedure](docs/how-to/releasing.md) has the steps. The change must be implemented,
  checked and committed on `main`. Never move or delete a remote version tag, whether a GitHub Release exists or not.
- Public items have doc comments (`missing_docs` is an error). Keep comments as dense as the surrounding code.
- The Rust blocks of `README.md`, of `docs/tutorial.md`, of the guides in `docs/guide/` (`containers.md` and `agents.md`
  included), of `docs/operations.md` and of `docs/how-to/upgrading.md` are doctests of `cicada-examples`
  (`ReadmeDoctests`, `TutorialDoctests`, `CoreGuideDoctests`, `HttpGuideDoctests`, `AppGuideDoctests`,
  `ActorsGuideDoctests`, `DesignGuideDoctests`, `ContainersGuideDoctests`, `AgentsGuideDoctests`, `OperationsDoctests`
  and `UpgradeGuideDoctests` in `examples/src/lib.rs`): a public API change fixes them in the same
  commit. Use `no_run` for blocks that start a server or need a database.
  A worked example names its file in `examples/`. User-facing behaviour goes in its layer guide, in the same commit.
  The program of the README is `examples/examples/quickstart.rs`, and the tutorial leads to it by diffs;
  `examples/tests/quickstart.rs` fails when the three differ.
- Generated references are checked for drift by a test and rewritten by a variable: a change to the command line
  regenerates `docs/reference/cli.md` and `docs/reference/server.md` (`CICADA_UPDATE_CLI=true`), one to a contract of a ready-made actor its file
  in `docs/reference/contracts/` (`CICADA_UPDATE_CONTRACTS=true`) and then `typescript/src/actors.gen.ts` (`npm run gen`
  in `typescript/`), one to the HTTP API, the
  routes of flow runs included, `docs/openapi.json` (`CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features`)
  and then `typescript/src/wire.gen.ts` (`npm run gen` in `typescript/`). Commit what they write.
- `docs/guarantees.md` names the tests behind each of G1–G6 and S1–S10, and `examples/tests/docs.rs` fails when a
  named test is gone or a guarantee has no row: a change that adds a guarantee, or a test that proves one, updates
  its row. The same file checks relative links and anchors of every Markdown file outside `target` and `backlog`.
- A new ADR gets its row in [docs/adr/README.md](docs/adr/README.md).
- The consumer skills route; the guides own the knowledge. `skills/cicada/SKILL.md` covers implementation;
  `skills/actor-design/SKILL.md` holds design and review methods and uses the sibling's resolver. Both skills'
  `metadata.cicada-version` equals the workspace version. Their routes, design template, methods and report structure
  are checked by `examples/tests/skill.rs`; new or renamed headings, guides and examples keep them resolving. Missing
  consumer advice goes into its guide.

## Work: the backlog

Work is a list of tasks in `backlog/` ([ADR 0109](docs/adr/0109-work-is-a-task-list-in-the-repository.md)), built by
one work loop.

- `backlog/tasks.json`: the tasks in order, one per line: id, status (`todo`, `doing`, `blocked`, `done`, `dropped`),
  phase, what it touches, what it comes after, and its brief. `python3 scripts/backlog.py` prints the state and what
  may start next; `python3 scripts/backlog.py check` checks the file, and the script tests run it.
- `backlog/briefs/`: one brief per task: the problem, the change, `Done when` with a check for each line, and what is
  out of scope. A task marked `"design": true` gets a `## Design` section from its builder before any code.
- `backlog/progress.md`: the owner's direction and standing decisions, then what the loop decided, landed and found,
  and what waits for the owner.
- Flow: one session, `/work` (`.claude/skills/work/SKILL.md`), takes the tasks that may start, has up to three
  `builder` subagents build them at once, each in its own worktree on the branch `task/<id>`, has a fresh `reviewer`
  subagent check each built task, lands each as one commit on `main` and gates each batch with E2E (ADR 0083). Tasks
  that touch the same crate or area are never built at once, but for two in `cicada` that change different files. The
  loop decides what a brief leaves open and writes it down; pushing, releasing and removing a feature wait for the
  owner.
- The only edits to `backlog/tasks.json` are a status, through `scripts/backlog.py set`, and a new task. A task is
  never deleted or rewritten to fit what was built; one that turned out wrong is `dropped` with a note.
- A new idea, or a finding outside the task at hand, becomes a new task with a brief.
- A landed change waits under the `— unreleased` heading of `CHANGELOG.md` until the owner asks for a release; see
  [releasing](docs/how-to/releasing.md). A change to the documentation alone needs no release.

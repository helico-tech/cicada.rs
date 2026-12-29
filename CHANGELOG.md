# Changelog

Releases of Cicada for Rust. The crates share one version. They are used as git dependencies, so pin a tag (README,
Using a release in another project).

Each section is headed `## X.Y.Z — YYYY-MM-DD`; the next version is `## X.Y.Z — unreleased` until it is released. While
the version is 0.x, a breaking change raises the minor number and anything else the patch number. A published tag never
moves: a correction is a new version.

## 0.43.1 — 2026-12-29

This patch changes how Cicada reads agent runs and identifies stored outputs. No changes to applications, stored data or configuration are needed.

### Changed

- `cicada-agents` — The stop, file and transcript readers now use the same code to interpret a run's journal and identify its container. Transcript readers decide whether HTTP requests can use the runtime when the node binds its routes. Direct Rust reads still use the configured runtime.
- `cicada-containers`, `cicada-server` — Cleanup now uses the output store's own rule for matching container names by prefix. Stored names and retention settings are unchanged.

## 0.43.0 — 2026-12-28

### Added

- `cicada-app`, `cicada-server` — Limit a `worker` token to actor types, for programs on one node that should not have
  the same rights. Write `hosts=` for the types that a program runs and `calls=` for those it only starts and sends to:
  `worker sha256:… shop hosts=shop.* calls=jobs.build` in `App::tokens`, or the same words after a token in
  `CICADA_WORKER_TOKEN`. A request beyond them is a `403`, and a turn that goes beyond them ends its message `failed`
  with the reason. The clients and the workers need no change, and the command line shows the server's reason
  ([limit a worker token](docs/guide/app.md#limit-a-worker-token-to-types),
  [a node, a runner and an app](docs/guide/server.md#a-node-a-runner-and-an-app),
  [ADR 0146](docs/adr/0146-a-worker-token-limited-to-actor-types.md)).
- `cicada-server` — Agent runs without Rust: name a catalog in `CICADA_AGENTS`, and `serve`, `dev` or
  `worker --server` hosts the flow `cicada.agent-run` with its container and its door. `CICADA_AGENTS_SECRETS` is the
  folder with the secrets. So one process has Docker and the key of the LLM, and an app starts runs with a token of
  `calls=cicada.agent-run` ([run agents](docs/guide/server.md#run-agents),
  [ADR 0148](docs/adr/0148-agent-runs-in-the-stock-server.md)).
- `cicada-agents`, `cicada-server` — Follow, read and stop an agent run over HTTP, from any node and in any language.
  Below `/agent-runs/{type}/{key}` are `transcript`, as Server-Sent Events and also while the run goes on, `files`,
  `files/content?path=` and `stop`. The `end` of the transcript has `{"cut": true}` when events are missing, and
  `Transcript::is_cut` says the same in Rust. A token with `calls=cicada.agent-run` may use them. The stock server
  always has them; add them to a host of your own with `App::routes` ([a run over
  HTTP](docs/guide/agents.md#a-run-over-http), [ADR 0149](docs/adr/0149-the-routes-of-an-agent-run.md)).
- `@helico-tech/cicada` — `AgentRunFlow` in `@helico-tech/cicada/actors`: `cicada.flow(AgentRunFlow, key)` starts an agent
  run of the stock server and waits for its end. `AgentRun`, `AgentContainer` and `DoorContainer` are the references of
  its three types.
- `@helico-tech/cicada` — `cicada.agentRun(key)`, an agent run of the stock server: a flow run with `transcript`, which
  follows what the agent does and connects again by itself, `files`, `download` and `stop`, which waits while the run has
  no container yet. `RunRequest`, `RunSpec`, `RunEnd` and `TranscriptEvent` are its types; an event of a kind that the
  package does not know reaches the program as it came ([run an agent](docs/guide/typescript.md#run-an-agent)).
- `cicada-agents` — `RunEnd.countsIncomplete` is `true` when what the door counted may not be all, as after a door that
  was killed. Look at it before you add up what runs cost. It needs a new door image
  ([how a run ends](docs/guide/agents.md#how-a-run-ends),
  [ADR 0150](docs/adr/0150-models-counts-and-thoughts-of-an-agent-run.md)).
- `cicada-agents` — `keepThoughts = false` in the `[llm]` section of a catalog keeps no thoughts of the model: not in
  the log, the transcript, the files or the copy of the session. It needs a new agent image ([keep no
  thoughts](docs/guide/agents.md#keep-no-thoughts)).
- `cicada-containers` — `expire_except` of `FolderOutputStore` and `ObjectOutputStore` leaves the outputs that you name,
  such as those of the jobs that still run, and `stored_name` gives the name to compare with
  ([retention](docs/guide/containers.md#retention)).
- `cicada-app` — `node_types(&args, &env)` gives the types that a `serve` or a `worker` names, for a host that explains
  why it does not have one.
- `cicada-containers` — `SECRET_FILES_LOST`, the reason of a container that ended because its secret files never
  arrived. A runtime of your own can give it
  ([write or wrap a runtime](docs/guide/containers.md#write-or-wrap-a-runtime)).

### Changed

- The repository is public, so no way to install needs a GitHub account. A token and `git-fetch-with-cli` that you set up
  for Cicada in your CI can go. The TypeScript package installs by the URL of its release file, with `npm install` or
  `bun add`; a file that you committed keeps working
  ([install the TypeScript package](docs/how-to/install.md#install-the-typescript-package)).
- **BREAKING** `cicada-server` — A token in `CICADA_OPERATOR_TOKEN`, `CICADA_WORKER_TOKEN` or `CICADA_READ_TOKEN` cannot
  have a space any more: what follows a space is a word that limits it to types. The server does not start with one and
  names the variable. Replace such a token; those of `openssl rand` have no space.
- **BREAKING** `cicada-server` — `worker --server` keeps the logs and files of containers in the folder that
  `CICADA_OUTPUTS` names. It ignored a folder before, with a warning. On the machine of the node, name the same folder as
  the node; else unset it. The worker does not start when it cannot write there
  ([containers in a process of their own](docs/guide/server.md#containers-in-a-process-of-their-own)).
- **BREAKING** `cicada-server` — `worker --server` removes no old logs and files from an `s3://` address any more, as it
  does not know which jobs still run. A node on that address does: give the node the same `CICADA_OUTPUTS`.
- **BREAKING** `cicada-agents` — `AgentRuns::transcript_router(&system)` is now `AgentRuns::routes(system)`, with the
  files and the stop next to the transcript. Give it to `App::routes`, where the tokens of the node guard it. To keep a
  login of your own, merge `Router::from(runs.routes(system.clone()))` under it in `App::http`. A run that is not there
  is `no-such-instance` and no longer `not-found`, and a key that is not valid is a `400`
  ([upgrade](docs/how-to/upgrading.md#upgrade-to-0430)).
- **BREAKING** `cicada-agents` — A Claude Code run uses the models that its spec names, and no longer every model of the
  catalog. Name those of its subagents in the new list `harness.models`, such as `"models": ["claude-haiku-5-5"]`.
  Without it, a subagent that asks for `haiku`, `sonnet`, `opus` or `fable` works with the run's own model. For Claude
  Opus 4.6, add `context-1m-2025-08-07` to the `betas` of the catalog. In Rust, `HarnessSpec::ClaudeCode` has the field
  `models`, and a `RunPolicy` of your own calls `.models(&llm_config, models)?` after `ResolvedLlm::new` ([the models of
  a run](docs/guide/agents.md#the-models-of-a-run)).
- **BREAKING** `cicada-agents` — Build the agent image and the door image again. `AGENTS_VERSION` is 8, so record the
  contract snapshots of your runs again with `CICADA_UPDATE_CONTRACTS=true`
  ([upgrade](docs/how-to/upgrading.md#agent-runs-in-0430)).
- `cicada-server` — The removal of old logs and files leaves those of a job that has not ended, and those of an agent run
  that goes on, however old they are.
- `cicada-containers` — `DockerRuntime` gives a container with secret files an init process only when its spec asks for
  one, also when the daemon adds one by default. The command of such a container starts through a second `/bin/sh`.

### Fixed

- `cicada-containers` — a node that died just after Docker started a container, before the container got its secret
  files, lost the job: it ended with exit code 1 without having run its command. Now the container is made again, and
  only when Docker proves that the command never ran
  ([ADR 0147](docs/adr/0147-a-container-without-its-secret-files.md),
  [the guide](docs/guide/containers.md#a-start-without-its-secret-files)).
- `cicada-containers` — a node that was killed while Docker started a container lost the job: it ended `failed` with
  "context canceled". `DockerRuntime` now reports such a container as `Created`, and the next node starts it.
- `cicada-containers`, `cicada-agents` — a `Stop`, a `Remove` or a cancel that came while the image was pulled did not
  keep the command from its start: a short one did all its work, and the job ended `stopped`. Now the command does not
  start, the container is removed, and the job ends `stopped` with the reason "stopped before its start". The same holds
  for an agent run. For this, when it took a second or more to make the container, the start is a turn of its own, and
  a job's `inputs` is built once more right before it. On a full node the start then waits behind all work that was due
  before it: with a queue of long pulls, containers that are made can stay unstarted until those pulls are done. A
  higher concurrency, or an image that is there, avoids it ([rules for
  hosts](docs/guide/containers.md#rules-for-hosts)).
- `cicada-agents` — a run that was stopped ends `stopped` when its door failed by itself, such as when the pull of the
  door's image failed. It ended `failed` with the reason `door`.
- `cicada-agents` — Many viewers can read the transcript of an ended run at once. Each held the whole file, up to
  32 MiB, until it left: 100 viewers took 3 GB. Now 100 take some 7 MB together. An output store of your own has to give
  the file in parts for this, with `open_file` ([reading a
  transcript](docs/guide/agents.md#reading-a-transcript)).
- `cicada-containers` — `FolderOutputStore` finds a line of a stored log without reading what comes before it, and
  readers of one log do not wait for each other. 100 readers catch up on 90,000 lines in 3 seconds, where they took 160,
  and are then as late as one reader is ([long logs](docs/guide/containers.md#keep-outputs-in-a-folder)).
- `cicada-agents` — an agent run survives a kill while its door starts: the door is made again and the agent, which
  waits for it, goes on.
- `images/server`, `images/agent`, `sample-service` — an image holds only the code of its own build context. The
  Dockerfiles keep one cargo `target` folder for every build on a machine, and cargo compares the times of files, so
  after a build of another branch an image could hold that branch's crates. Each build now gives the files of its
  context the time of the build, so the crates of the workspace are compiled again and the ones of the registry are
  not. The `target` cache is locked, so two builds at once take turns. A Dockerfile of an earlier version has
  neither, so building one on the same machine can still mix versions.

## 0.42.1 — 2026-12-27

### Added

- `@helico-tech/cicada` — Bun 1.5.0 or later is a supported runtime, next to Node 26: the gate runs the tests, the live
  tests and the referee on both, `engines.bun` names the oldest Bun, and a worker that `bun build --compile` made for
  Linux runs a flow in the E2E suite, also after it was killed in the middle
  ([ADR 0145](docs/adr/0145-bun-is-a-runtime-of-the-typescript-package.md),
  [run it on Bun](docs/guide/typescript.md#run-it-on-bun)).

### Fixed

- `@helico-tech/cicada` — `startDevNode` works on Bun: it called `unref` on the pipes of the node, and Bun's pipes have
  none.
- `@helico-tech/cicada` — A worker on Bun sends its own calls over `node:http`: Bun runs at most 256 requests of `fetch`
  at once, and slow calls in steps held up `/leases/renew`, so leases were lost and work was done again. These calls
  read `HTTP_PROXY`, `HTTPS_PROXY` and `NO_PROXY`, but `NO_PROXY` without CIDR ranges and without the subdomains of a
  plain domain. A `fetch` that your program put in place of the global one is still used. The guide names what else
  differs on Bun, such as that limit for your own calls and `BUN_CONFIG_MAX_HTTP_REQUESTS`.

## 0.42.0 — 2026-12-27

### Added

- Documentation — How to build a UI or a script on the HTTP API: which token, what to ask first, the lists and counts,
  what sends hints and what to poll, how to miss no failure, and logs. A TypeScript example shows a node with a `read`
  token: its runs, open failures, workers and the log of a running container
  ([build a UI or a script](docs/guide/http.md#build-a-ui-or-a-script),
  [the dashboard](typescript/examples/dashboard/README.md)).
- `cicada`, `cicada-axum`, `cicada-client`, `cicada-app`, `@helico-tech/cicada` — Pause, resume or delete many actors in
  one call, by address or by prefix and labels, at most 1000 per call: `cicada pause actors --label tenant=acme`,
  `resume actors` and `delete actors`, which asks first unless it gets `--yes`. Over HTTP these are
  `POST /actors/bulk-pause`, `/bulk-resume` and `/bulk-delete`, in Rust `bulk_pause_actors`, `bulk_resume_actors` and
  `bulk_delete_actors` on `ActorSystem` and `ActorClient`, in TypeScript `cicada.bulkPauseActors`, `.bulkResumeActors`
  and `.bulkDeleteActors`. A selection that is empty or `null` is refused. It is also the way to empty a type before
  you remove it. **BREAKING** for code that matches every `OpError`: add `DeleteStopped`, a bulk delete that failed half
  way ([act on many actors](docs/operations.md#pause-resume-or-delete-many-actors),
  [ADR 0144](docs/adr/0144-bulk-actions-on-actors.md)).
- `cicada`, `cicada-axum`, `cicada-client`, `cicada-app`, `@helico-tech/cicada` — Repair the state of an actor that no
  longer decodes, and keep its messages and children: `cicada replace state ADDR --file FILE --expected-version N`,
  `PUT /actors/{type}/{key}/state`, `replace_state` on `ActorSystem` and `ActorClient`, and `cicada.replaceState` in
  TypeScript. It is refused while a turn runs, and when the actor has another version than you read
  ([repair a state](docs/operations.md#repair-the-state-of-an-actor),
  [ADR 0143](docs/adr/0143-an-operator-replaces-a-state.md)).
- `cicada-app` — `cicada get workers` lists the workers over HTTP, in Rust and in TypeScript, with their status, types,
  running turns and first and last time seen. `cicada get worker ID` shows one with its running turns. The terminal UI
  has both as `:workers` and `:worker ID` ([the worker list](docs/operations.md#worker-list)).
- `cicada`, `cicada-axum`, `cicada-client`, `cicada-app`, `@helico-tech/cicada` — What each worker is: its label, host
  name, runtime, Cicada version, application version and concurrency, in `GET /workers`, `cicada get workers` and the
  terminal UI. `GET /workers/{worker}` gives one worker with its running turns: `ActorClient::worker` in Rust,
  `cicada.workers.get(id)` in TypeScript. The workers fill it in; `label` and the application version are options of both.
  A worker of an `App` over HTTP now takes `--node-label` and `CICADA_NODE_LABEL`, as a node does.
  **BREAKING**: upgrade the nodes before the workers, as an older node refuses the new field `about` of `POST /leases`.
  In code that builds `WorkerInfo`, `WorkerView`, `LeaseTurnsRequest` or `WorkerConfig` with every field, add the new
  ones ([say what the worker is](docs/guide/http.md#say-what-the-worker-is),
  [ADR 0139](docs/adr/0139-what-a-worker-is.md)).
- `@helico-tech/cicada` — A call for every route of the HTTP API but the lease routes, which the worker has, and the registration of a type, which a node does for the types it hosts: `stats`, `purgeMailbox`, `caused`,
  `bulkCancel`, `bulkRetry` and `removeType` on the client, and the groups `nodes`, `workers`, `turns`, `projections`
  (with `changes`, the hints of a projection) and `watches`. A test compares the routes of `docs/openapi.json` with the
  client, so a new route needs a call or a reason. See "Look at the node, and act on it" in the TypeScript guide.

- `cicada-axum`, `cicada-app` — `GET /openapi.json` of a node describes every described route it serves, those of flow
  runs among them when the app adds `flow_routes`, and itself (`getOpenapiDocument`). So a client generated from a live
  node has the flows. A host can describe its own routes: return an `ApiRoutes`, a router with its OpenAPI document, from
  `App::routes`, and give each route the token scope it needs. Without `App`, `actor_api_documenting` gives the API with
  the merged document ([describe your routes](docs/guide/http.md#add-your-own-routes-to-the-document),
  [ADR 0125](docs/adr/0125-one-openapi-document-per-node.md)).

- `cicada-app` — A token that only reads. A line of `App::tokens` with the scope `read` reaches every `GET` that the
  node's OpenAPI document describes, and nothing that writes. **It opens every state and every message, with the secrets
  in them.** A token may have several scopes and a name: `read,worker sha256:… shop-backend` is what a program needs
  that sends a message and waits for its outcome. The lines of today stay valid
  ([authentication](docs/guide/app.md#authentication), [ADR 0126](docs/adr/0126-a-read-scope-and-names-on-tokens.md)).
- `cicada-app` — One log line for each write that needs an `operator` token, such as a delete or a purge, with the name
  of the token, the method, the path and the status: `cicada::audit: token=arjan method=POST path=… status=200`, or
  `status=unanswered` when the client went away before the answer
  ([who changed what](docs/guide/app.md#who-changed-what)).
- `cicada-server` — `CICADA_READ_TOKEN`, and several tokens in each of the three variables, with names:
  `CICADA_WORKER_TOKEN=vm1:<new>,vm1:<old>`. So a token can be replaced without a break
  ([set the tokens](docs/guide/server.md#set-the-tokens)).
- `cicada-axum`, `cicada-client`, `@helico-tech/cicada` — `GET /node` tells a client which node answers: its versions,
  the operations it serves, whether it runs as `dev`, its settings, and the scopes and the name of the caller's token.
  It answers during a store outage too. Call `ActorClient::serving_node` in Rust and `cicada.node()` in TypeScript
  ([ask a node what it is](docs/guide/http.md#ask-a-node-what-it-is), [ADR 0127](docs/adr/0127-what-a-node-is.md)).
- `cicada`, `cicada-app` — `GET /nodes` and `GET /nodes/{node}` show the settings of every node, among them the
  concurrency, the claim limit and how long outcomes are kept. `cicada get node ID` prints them, and
  `cicada get nodes -o wide` has the columns `CONCURRENCY` and `MAX-LOST-CLAIMS`
  ([the node table](docs/operations.md#node-table)).
- `cicada-actors`, `cicada-client`, `@helico-tech/cicada`, `cicada-app` — The list of flow runs. `GET /flows` lists the
  runs of every flow, newest first, by type, status, prefix, label, parent, start and end; `GET /flows/stats` counts
  them per flow and status; `GET /flows/types` gives each flow with the schema of its input. In TypeScript these are
  `cicada.flows.list`, `.stats` and `.types`, in Rust `ActorClient::list_runs`, and on the command line
  `cicada get runs --status failed`. The routes come with `flow_routes`; the list needs `.project(FlowRuns)`
  ([list and count runs](docs/guide/http.md#list-and-count-runs), [ADR 0128](docs/adr/0128-the-list-of-flow-runs.md)).
- `cicada-actors`, `cicada-client`, `@helico-tech/cicada`, `cicada-app` — Cancel or retry many flow runs in one call, by
  address or by a filter of the list: `POST /flows/bulk-cancel` and `POST /flows/bulk-retry`, `cicada cancel runs` and
  `cicada retry runs`, `cicada.flows.cancel` and `.retry`, and `ActorClient::bulk_cancel_runs` and `bulk_retry_runs`. A
  call takes at most 1000 runs, skips the runs that it does not fit, and can be repeated: no run is asked twice. After 5
  seconds it stops at the next run that it could ask. With `endedUntil` a retry leaves out runs that failed again, and a
  cancel by filter leaves out runs whose last cancel failed. It needs an `operator` token
  ([retry or cancel many flow runs](docs/operations.md#retry-or-cancel-many-flow-runs),
  [ADR 0136](docs/adr/0136-bulk-actions-on-flow-runs.md)).
- `cicada`, `cicada-axum`, `cicada-client`, `cicada-app`, `@helico-tech/cicada` — Counts per type. `GET /stats`,
  `cicada stats` and `:stats` in the terminal UI give the counts of each type and the total, also of a type that is no
  longer registered but still has failures. New are the paused actors, the running turns, the messages that are due and
  the failures that nobody retried or dismissed ([count what is stored](docs/guide/http.md#count-what-is-stored),
  [ADR 0137](docs/adr/0137-counts-per-type-and-the-paused-actors.md)).
- `cicada`, `cicada-axum`, `cicada-client`, `cicada-app`, `@helico-tech/cicada` — Find the paused actors:
  `cicada get actors --paused`, `:paused` in the terminal UI, `GET /actors?paused=true`,
  `ActorFilter::new().paused(true)` in Rust and `cicada.list({ paused: true })` in TypeScript
  ([list the paused actors](docs/guide/http.md#list-the-paused-actors)).
- `cicada`, `cicada-axum`, `cicada-client`, `cicada-app`, `@helico-tech/cicada` — Pause a whole type in an incident:
  `cicada pause type mailer` holds every actor of it, also one that is created later, on nodes and on workers over HTTP,
  until `cicada resume type mailer`. Over HTTP it is `POST /types/{name}/pause` and `/resume`, in Rust `pause_type` and
  `resume_type`, in TypeScript `cicada.pauseType` and `.resumeType`. `GET /types` and `get types` show it as `paused`.
  It holds only once every node runs 0.42.0 ([pause a type](docs/operations.md#pause-a-type),
  [ADR 0140](docs/adr/0140-pause-a-type.md)).
- `cicada`, `cicada-axum`, `cicada-client`, `cicada-app`, `@helico-tech/cicada` — See which projections are stored though
  the node no longer declares them: `cicada get projections --undeclared`, `undeclared` in `GET /projections`,
  `undeclared_projections` in Rust and `cicada.projections.undeclared()` in TypeScript
  ([remove a projection](docs/operations.md#remove-a-projection)).
- `cicada-actors` — A run over HTTP also has its `type`, `key`, `labels` and `parent`. A row of `cicada.flow-runs` also has
  `phase` (`active` or `ended`, a filter too), `armed`, `retries`, `tries` and `notRetryable`.
- `cicada-actors` — The state of a permit pool and of a placement pool says since when each request waits or holds, in the
  field `since` of `holders` and `waiting` ([permit pool](docs/guide/actors.md#permit-pool),
  [ADR 0129](docs/adr/0129-since-when-a-request-waits.md)).
- `cicada-actors` — `DeadLettersMsg::DiscardAll { before }` clears the letters recorded before a time, or all of them
  ([dead letters](docs/guide/actors.md#dead-letters)).
- `@helico-tech/cicada` — Typed references of the ready-made actors in the new entry `@helico-tech/cicada/actors`:
  `cicada.send(Permits("builders"), "Resize", { capacity: 4 })` is checked by the compiler
  ([ready-made actors](docs/guide/typescript.md#ready-made-actors)).
- `cicada`, `cicada-axum`, `cicada-client`, `cicada-app`, `@helico-tech/cicada` — Find the failures that still need work.
  `GET /outcomes?status=failed&handled=false` lists those that nobody retried. New filters of outcomes are `handled`,
  `until`, `messageType`, `errorContains`, `node` and `correlationId`; on the command line
  `cicada get outcomes --status failed --handled false --error-contains "refused"`. An outcome shows `retriedBy`, the
  copy that a retry sent ([open failures](docs/operations.md#open-failures),
  [ADR 0130](docs/adr/0130-find-open-failures-and-what-ran-where.md)).
- `cicada`, `cicada-axum`, `cicada-client`, `cicada-app`, `@helico-tech/cicada` — Retry what the list shows. A bulk retry
  takes the filters of `GET /outcomes`: an actor, a prefix, a type, a text in the error and a time. List the failures
  first, then send exactly those again: `cicada retry messages --prefix order/ --error-contains "refused"`
  ([retry after an incident](docs/operations.md#retry-after-an-incident),
  [ADR 0135](docs/adr/0135-dismiss-failures-and-retry-by-the-list.md)).
- `cicada`, `cicada-axum`, `cicada-client`, `cicada-app`, `@helico-tech/cicada` — Dismiss a failure that nobody will
  retry: `cicada dismiss message ID` or `cicada dismiss messages` with a filter, `POST /messages/bulk-dismiss`,
  `bulk_dismiss` in Rust and `bulkDismiss` in TypeScript. It leaves the open failures, and a bulk retry skips it.
  Nothing is deleted, and its id still sends it again ([dismiss a failure](docs/operations.md#dismiss-a-failure)).
- `@helico-tech/cicada` — `bulkCancel`, `bulkRetry` and `bulkDismiss` throw a `TypeError` for a filter that is
  `undefined` or `null` and for a field that they do not take, as the call would act on more messages than you meant.
- `cicada`, `cicada-axum` — What ran where, and how long: an outcome and `GET /messages/{id}` have `node` and `startedAt`,
  and a running turn has `startedAt`. `cicada get turns` shows it. A failure of the claim limit names no node, as none
  ran it.
- `cicada`, `cicada-axum`, `cicada-client`, `cicada-app`, `@helico-tech/cicada` — What waits for a free node.
  `GET /messages?overdue=true`, or `cicada get messages --overdue`, lists the next message of each actor that is due while
  nobody runs it, the longest overdue first. `messageType` and `correlationId` filter pending messages too. In Rust
  `list_pending` takes a `MessageFilter`, and a prefix as before. **BREAKING** if you give it a `&&str` or an
  `&Arc<str>`: write `prefix` for `&prefix`, or `&*prefix`
  ([what waits for a node](docs/operations.md#what-waits-for-a-node)).

- `cicada-containers`, `cicada-agents`, `cicada-client`, `cicada-app`, `cicada-server`, `@helico-tech/cicada` —
  Container jobs over HTTP. `GET /containers` lists the jobs of every type with one word for how each went, its exit
  code and its times, by type, status, prefix, label and creation; `GET /containers/{type}/{key}` gives one with its end
  and where this node reads its log. Neither has the job's request, as its environment can hold tokens; the reason of
  an end can quote a part of it, such as the image. In TypeScript these are `cicada.containers.list` and `.get`, in Rust
  `ActorClient::list_containers` and `get_container`, and on the command line `cicada get containers --status failed` and
  `cicada get container ADDR`. `cicada-server` has them; another host adds `.project(ContainerJobs)` and
  `ContainerRoutes`, and `AgentRuns::add_containers` adds the containers of agent runs
  ([see container jobs over HTTP](docs/guide/containers.md#see-container-jobs-over-http),
  [ADR 0132](docs/adr/0132-container-jobs-over-http.md)).
- `cicada-containers`, `cicada-client`, `cicada-app`, `cicada-server`, `@helico-tech/cicada` — The log of a container
  job, live and stored. `cicada logs cicada.container/build-42 -f --tail 10` prints the last lines and each new one
  until the job has ended. In TypeScript there are `cicada.containers.log` and `.followLog`, in Rust
  `ActorClient::read_container_log` and `follow_container_log`, over `GET /containers/{type}/{key}/log` and
  `/log/stream`. The log comes from the container on a node whose Docker has it, and else from the output store or the
  tail in the job's end; each answer says which. A reader that is cut off goes on after its last line, also at another
  node ([read the log of a job](docs/guide/containers.md#read-the-log-of-a-job), [ADR
  0138](docs/adr/0138-the-log-of-a-container.md)).
- `cicada-containers`, `cicada-client`, `cicada-app`, `cicada-server`, `@helico-tech/cicada` — The files that a
  container job left, such as a report or the patch of an agent. `cicada get files ci.build/main` lists them and
  `cicada download ci.build/main /out/report.html` saves one. In TypeScript there are `cicada.containers.files` and
  `.download`, in Rust `ActorClient::list_container_files` and `download_container_file`, over
  `GET /containers/{type}/{key}/files` and `/files/content?path=`. A browser saves such a file and never opens it. They
  need a `read` token and a host with an output store. **BREAKING** for an app with a command of its own named
  `download`: rename it
  ([download the files of a job](docs/guide/containers.md#download-the-files-of-a-job),
  [ADR 0141](docs/adr/0141-the-stored-files-of-a-container-job.md)).
- `cicada-server` — The logs and files of containers are kept when the containers are gone. `CICADA_OUTPUTS` says where:
  a folder, `s3://bucket/prefix` with the `AWS_…` variables, or `none`. They are removed after
  `CICADA_OUTPUTS_KEEP_DAYS`, 30 by default. The image keeps them in `/data/outputs`
  ([keep logs and files](docs/guide/server.md#keep-logs-and-files),
  [ADR 0142](docs/adr/0142-an-output-store-in-the-stock-server.md)).
- `cicada-containers`, `@helico-tech/cicada` — A container in one call can keep files: `Run::outputs("/out")` in Rust,
  `outputs: "/out"` in `step.container` of TypeScript. The node needs an output store
  ([keep the files of a run](docs/guide/containers.md#keep-the-files-of-a-run)).
- `cicada-app` — `node_store(args, env)` says whether a command runs on SQLite, on PostgreSQL or over HTTP, for a host
  that sets itself up by that.
- `cicada-containers` — `OutputStore::open_file` gives a stored file with its size and a stream of its contents. It has
  a default that reads the whole file, so a store of your own compiles as it is; forward it when you wrap one ([keep
  outputs](docs/guide/containers.md#keep-outputs)).
- `cicada-containers` — `ContainerRuntime::logs_tail` gives the last lines of a log, each with the cursor to go on from.
  It has a default, so a runtime of your own compiles as it is; forward it when you wrap one
  ([write or wrap a runtime](docs/guide/containers.md#write-or-wrap-a-runtime)).
- `cicada-actors`, `cicada-client`, `cicada-app`, `@helico-tech/cicada` — See why a flow run does not go on, and move it
  on. A run whose turn failed for good still said `running`; it now has `stuck` with the reason, the error and the time.
  `cicada get runs --stuck` or `GET /flows?stuck=true` finds these runs, and `cicada retry run ADDR` or `POST
  /flows/{type}/{key}/retry` moves one on. A run also says when its next turn is due, how often its step failed with the
  last error, and whether it is paused ([find a stuck run](docs/guide/actors.md#find-a-stuck-run-and-move-it-on), [ADR
  0133](docs/adr/0133-why-a-flow-run-is-stuck.md)).
- `cicada-actors`, `cicada-client`, `cicada-app`, `@helico-tech/cicada` — The steps of a flow run: `cicada get run ADDR`
  prints them, and `GET /flows/{type}/{key}?include=steps` gives them; `include=results` adds what each returned and
  `include=input` the input of the run. In Rust `ActorClient::get_run_with`, in TypeScript
  `run.get({ include: "steps" })` ([flow runs over HTTP](docs/guide/http.md#flow-runs-over-http)).
- `cicada-actors`, `cicada-client`, `cicada-app`, `@helico-tech/cicada` — Labels at the start of a run over HTTP, to
  find it by: `cicada run ADDR --label tenant=acme`, `ActorClient::start_run_with`, and `run.start(input, { labels })`.

### Changed

- `cicada-containers` — `FolderOutputStore::expire` stops between two containers when its future is dropped, so a node
  that stops no longer waits for the whole removal.
- **BREAKING** `cicada-server` — The image writes the logs of containers to `/data/outputs` in its volume, at most 64
  MiB for each container and for 30 days. Set `CICADA_OUTPUTS=none` to turn it off
  ([upgrading](docs/how-to/upgrading.md#upgrade-to-0420)).
- `cicada-app` — The default pool on PostgreSQL counts the projections of the node too: its concurrency plus 4 plus one
  for each projection, and at least 20. So a node on its defaults no longer warns about its pool. With
  `--types none` a node runs no turns, so its concurrency no longer counts and its default pool can shrink: with
  `CICADA_CONCURRENCY=40` from 44 to 20. Set `CICADA_STORE_POOL_SIZE` if it needs more.
- `cicada-server` — The server always keeps two lists, the flow runs and the container jobs, and each takes a connection
  of its pool on PostgreSQL: 22 with the default concurrency. `images/server/compose.yml` passes
  `CICADA_STORE_POOL_SIZE` and `CICADA_CONCURRENCY` on. If you set the pool, check that it is large enough; the start
  warns when it is not ([before the first node](docs/how-to/upgrading.md#before-the-first-node-of-0420)).
- **BREAKING** `cicada-containers` — `cicada.container` has version 2, for the new `outputs`. Upgrade every node and
  worker that hosts it together, and before the flows that use `outputs`.
- **BREAKING** `cicada` — `TypeView` has the field `paused`: if you build one yourself, add `paused: false`. In place of
  `TypeView::from(&registered)` write `TypeView::of(&registered, paused)`.
- `cicada-app` — The table of `cicada get types` has the column `PAUSED`, before `MESSAGES`.
- **BREAKING** `cicada` — `StartFlowRunRequest` has the field `labels`. If you build one yourself, add
  `labels: Default::default()`. `ActorClient::start_run(&run, input)` is as before.
- `cicada` — A bulk retry of messages with a filter stops after 5 seconds, with `more: true` when one more message
  matches, so that the caller gets an answer: call again while `more` is true
  ([retry after an incident](docs/operations.md#retry-after-an-incident)).
- **A `worker` token reads more of a flow run**: also its input, its steps and their results, when it knows the key. It
  could already lease the turns of the run with the whole state
  ([authentication](docs/guide/app.md#authentication)).
- `cicada-app` — The tables of `cicada get run` and `cicada get runs` have the column `STUCK`, before `STARTED`, and
  `-o wide` has `NEXT-TURN` at the end. `get run` prints the steps below its table.
- **BREAKING** `cicada` — The store needs PostgreSQL 12 or later. A node refuses to start on an older server, with both
  versions in the error, and leaves the database as it is. Check `SHOW server_version`, and move to 12 or later before
  the first new node starts ([upgrade to 0.42.0](docs/how-to/upgrading.md#upgrade-to-0420)).
- **BREAKING** `cicada-app` — `dismiss`, `download`, `logs` and `replace` are commands now. A host command with one of
  these names, or such an alias, fails every start: rename it ([change your
  code](docs/how-to/upgrading.md#change-your-code-for-0420)).
- **BREAKING** `cicada-containers` — An `OutputStore` of your own that drops lines in `append_logs` must say which, with
  the new method `keeps`, which gives a closure (`LineRule`); without it a reader can miss lines when it goes from the
  container to the store. A store that keeps every line needs no change, and one that wraps another passes the call on.
- `cicada-agents` — The transcript of a run follows the container on every node whose container runtime has it, also
  when the run is pinned to another node, and no longer tries to follow one that is not there. A viewer past the 32
  follows asks the container for new lines, so it no longer needs an archiver.
- **BREAKING** `cicada-containers` — Every container job has base contract version 2: its state also has the container's
  `name`, `startedAt` and `endedAt`. Saved jobs stay as they are, but once a new node or worker that hosts a type has
  started, older ones run no more turns of it: upgrade those together. If you build a `ContainerState` field by field,
  add `name: None, started_at: None, ended_at: None`, or start from `ContainerState::new`
  ([upgrade to 0.42.0](docs/how-to/upgrading.md#upgrade-to-0420)).
- **BREAKING** `cicada-actors`, `cicada-server` — `FlowRuns` finds every flow by its contract, also those of workers in
  other languages. Write `.project(FlowRuns)` in place of `FlowRuns::of::<A>().flow::<B>()` and `FlowRuns::named("…")`:
  `of`, `flow`, `named` and `flow_named` are gone. Remove `CICADA_FLOWS`, which `cicada-server` no longer reads: it always
  keeps the list. The list is built once more after the upgrade
  ([upgrade to 0.42.0](docs/how-to/upgrading.md#upgrade-to-0420)).
- `cicada-actors` — An actor whose state is not a flow run's leaves a warning in the log and no longer holds up the list of
  runs. `flow_routes` logs a warning when the host does not declare `FlowRuns`.
- **BREAKING** `cicada`, `cicada-axum` — `NodeInfo` and `NodeView` have the field `settings`, and `ApiConfig` has
  `app_version`. If you build one field by field, add `settings: None`, or `..ApiConfig::default()`
  ([upgrade to 0.42.0](docs/how-to/upgrading.md#upgrade-to-0420)).
- **BREAKING** `cicada-actors` — `cicada.permits` and `cicada.placement` have contract version 3 and `cicada.dead-letters`
  version 2. Saved actors stay as they are, but once a new node that hosts them has started, older nodes run no more
  turns of them. If you build a `PermitHolder`, `WaitingRequest`, `PlacementHolder` or `PlacementAsk` yourself, add
  `since: None`; a `match` on `DeadLettersMsg` without a wildcard needs an arm for `DiscardAll`
  ([upgrade to 0.42.0](docs/how-to/upgrading.md#upgrade-to-0420)).
- **BREAKING** `cicada`, `cicada-client`, `cicada-app` — `StatsView::failed` is a `u64`: write `stats.failed` in place of
  `stats.failed.unwrap_or(0)`. `StoreStats` is no longer `Copy`, and `ProjectionListView` has the field `undeclared`. The
  table of `cicada stats` has a row per type, with the total in the last one. Upgrade the nodes before the clients:
  against an older node `stats` and `projections` of `ActorClient` fail, with those commands, and `cicada.stats` of the
  TypeScript client throws a `ResponseError`
  ([upgrade to 0.42.0](docs/how-to/upgrading.md#upgrade-to-0420)).
- `cicada` — The database moves to schema version 28 with additive migrations. **The first new node builds four indexes
  on the outcomes, the pending messages and the actors while writes wait**: with millions of rows, upgrade at a quiet
  time. Nodes of 0.41.0 keep running, but one cannot start again on the migrated database
  ([upgrade to 0.42.0](docs/how-to/upgrading.md#upgrade-to-0420)).
- **BREAKING** `cicada` — `OutcomeRecord`, `OutcomeView` and `MessageStatusView` have the new fields `retried_by`,
  `dismissed_at`, `node` and `started_at`, and `RunningTurn`, `RunningTurnView` and `MessageStatus::Running` have
  `started_at`. If you build one yourself, or match `Running` without `..`, add them
  ([upgrade to 0.42.0](docs/how-to/upgrading.md#upgrade-to-0420)).
- **BREAKING** `cicada`, `cicada-client` — `bulk_retry` has a type of its own for what it takes. With `ActorClient` write
  `BulkFailuresRequest::ids(…)` or `::prefix(…)` in place of `BulkRequest::ids(…)` or `::filter(…)`; with `ActorSystem`
  write `FailureSelection::Ids(…)` or `::Matching(OutcomesQuery::new().prefix(…))` in place of `BulkSelection`.
  `bulk_cancel` is as before ([upgrade to 0.42.0](docs/how-to/upgrading.md#upgrade-to-0420)).
- `cicada-actors` — A redrive of the dead letters marks the failed message as retried. It leaves the open failures, and a
  bulk retry no longer sends it a second time.
- `cicada-app` — `cicada get turns` has the column `STARTED`, before `LEASE`.

- **BREAKING** `cicada-server` — A token with a comma or a colon in it no longer works: these characters now separate
  tokens and names. Replace it before you upgrade; the server tells only some of them at its start
  ([upgrade to 0.42.0](docs/how-to/upgrading.md#upgrade-to-0420)).
- `cicada-app` — `GET /openapi.json` takes a `read` or a `worker` token, where it needed `operator`, and `HEAD` needs
  what `GET` needs. The document names the scope `read` on every `GET`, both scopes where either is enough, and a `403`
  on each route where a known token can be refused.
- `cicada-containers` — **BREAKING** With an output store, the actor removes what is stored under a container's name
  before it makes a new container of that name. If your host stores something under the name before the start, add
  `const CLEAR_STORE: bool = false;` to its `impl ContainerJob`, or those files are gone. A store that keeps failing now
  ends the job as `runtimeErrors` before its container is made
  ([a new container starts with an empty store](docs/guide/containers.md#a-new-container-starts-with-an-empty-store)).
- `cicada` — A projection can take types by their contract. Add
  `fn takes(&self, contract: &Contract) -> bool { contract.accepts("Approve") }` to its `impl Projection`, and every
  registered type it accepts is a source, whoever hosts it. A type that is registered later appears with the first
  change of one of its actors ([types found by their contract](docs/guide/core.md#types-found-by-their-contract),
  [ADR 0124](docs/adr/0124-projections-find-their-types-by-contract.md)).
- `cicada` — Reads of a projection's rows have more conditions: `filter_any` for several values of a field, `prefix`,
  `label` and `parent` of the source actor, `ord` for a range of the order, and `version` for one version, complete or
  not. `count_by(&["state"])` counts the rows for each value of a filter field
  ([filter and count rows](docs/guide/core.md#filter-and-count-rows)).
- `cicada` — `ProjectionStatus::sources`, the types a projection names and those it takes. `GET /projections` lists the
  same as `sources`.
- `cicada` — A commit that leaves an actor's rows of a projection as they were writes no rows and sends no hint.
- **BREAKING** `cicada-app`, `cicada-actors` — Inside `App::routes`, flow routes that you merge or nest into a router of
  your own need an `operator` token, where a `worker` token was enough, and are not in the document: a plain `Router`
  drops their description. Give them a call of their own, `.routes(flow_routes)`, beside the one of your router. For a
  prefix write `.routes(|system| flow_routes(system).nest("/v1"))`. An app that has `App::routes(flow_routes)` already
  needs no edit.
- **BREAKING** `cicada-actors` — `flow_routes` returns an `ApiRoutes`. In a server of your own, without `App`,
  `router.merge(flow_routes(system))` works as before. To put a layer on it, write
  `Router::from(flow_routes(system)).layer(…)`. `flow_openapi_document()` is gone: use
  `flow_routes(system).document()`, or `docs/openapi.json`, which now has these routes. `docs/openapi-flows.json` is gone.
- **BREAKING** `cicada-axum` — `WORKER_ROUTES`, `OPEN_ROUTES`, `FLOW_ROUTES` and `route_scope` are gone, as each route
  states its scope in its description. A host with a token check of its own takes `scopes()` of an `ApiRoutes`, such as
  the one of `actor_api_documenting`, and asks it `needed(method, matched_path)`, which gives the scopes that
  are enough, or `None` for an open route. `Scope` has the variant `Read`, for which a `match` needs an arm.
- **BREAKING** `cicada-axum` — The OpenAPI document has the title `Cicada HTTP API` and no longer the 15 schemas that
  nothing referred to, such as `PageQuery` and `ActorPath`. The parameters are in each operation, as before.
- **BREAKING** `cicada-app` — Two routes of `App::routes` whose documents give one schema name to different schemas fail
  the start, with the name in the error. The type of the closure's result is a parameter now, so `|_| todo!()` needs a
  type.
- `@helico-tech/cicada` — The types in `wire` come from one document. All names are as before; the types of query
  parameters, such as `wire.PageQuery`, no longer allow `null`, which no route took.

### Fixed

- `cicada-containers` — The end of a container job whose collection failed half way, or was ended by a `Remove`, counts
  the files that the output store has by then, in `stored` and `bytes` of its `outputs`. It said 0 after a `Remove`, and
  when the store or the runtime had failed too often in a row ([outputs at the end](docs/guide/containers.md#outputs-at-the-end)).
- `cicada`, `cicada-actors` — A retry keeps the sender of a message: by id, in bulk, of a flow run, and as the redrive
  of a dead letter. So a flow that waits for a `Reply` that failed goes on when you retry it. Before, the copy had no
  sender: the flow ignored it and waited for ever, and the failure no longer showed as open. For such a flow, retry the
  failed `Reply` once more by its id. An actor of yours that compares `turn.message().from` now takes a retried message
  as one from that sender. No request can name a sender ([retry after an
  incident](docs/operations.md#retry-after-an-incident), [ADR 0134](docs/adr/0134-a-retry-keeps-the-sender.md)).
  **BREAKING** if you build a `TurnSend` or a `TurnSendView` field by field: add `retry_of: None`. Upgrade the nodes
  before a worker that hosts the dead letters.
- `cicada-containers` — A container job that is deleted and made again under its key shows only its new log and files. It
  showed those of the old job too, and when the old log was cut, the new one was never stored.
  A job that is stopped before it has a container shows nothing of the old one.
- `cicada-containers` — The `LogArchiver` reads a container that was removed and made again under its name between two
  rounds. It took the new one for the old one and did not read it while it ran, so its log was lost when the container
  was. A late write of the old container no longer puts old lines into the log of the new one either. For this,
  `ContainerSummary` has an `id`. **BREAKING** if a test of yours compares `FakeRuntime::list` with
  `ContainerSummary::new(…)`: compare the `name` and the `status`. If you have a `ContainerRuntime` of your own, set `id`
  in its `list` ([archive the logs](docs/guide/containers.md#archive-the-logs)).
  A stored log now starts with a cursor before it has lines. If your code reads a container on from the store, pass
  `end.read_from()` to `logs_since` and `follow_logs` in place of `end.cursor`
  ([one write](docs/guide/containers.md#one-write-for-lines-and-cursor)).
- `cicada-containers` — A container that ran out of memory always says so. On a busy machine Docker says it a moment after
  the exit, and the job then ended as `Exited` with code 137. `DockerRuntime` now looks again for up to a second when a
  container with a memory limit ends with that code. One that was killed for another reason still ends as 137, up to
  that second later ([runtime calls](docs/guide/containers.md#runtime-calls)).
- `cicada` — The changes of a projection also name a deleted actor whose type the projection no longer takes, or whose
  type was removed right after it. Without that hint a screen kept showing its rows.
- `cicada` — On PostgreSQL, listings and counts stay as fast as on a new connection. After some requests PostgreSQL could
  keep one plan for all values, and then a page of the runs of one parent took 63 ms in place of 4, and a count 530 ms in
  place of 120, at 1,000,000 rows. This holds for actors by label, the rows of a projection and their counts, and with
  them the list of flow runs
  ([ADR 0131](docs/adr/0131-listings-are-planned-with-their-values.md)).
- `cicada` — On PostgreSQL a node with a changed contract starts while other nodes keep creating actors of the type. The
  registration waited until no create was under way: with 32 senders to new actors that took up to 23 seconds or failed the
  start after 30, and with 64 every start failed. Now it takes less than 0.2 seconds, in which new creates wait. When a
  create takes longer than a second, the others wait for a second and go on for up to 3, in turns, at every start with a
  changed contract until that create has ended. Claims and other sends of a node wait too in that second when more creates
  wait than its pool has connections ([changing a contract](docs/operations.md#changing-a-contract)).
- `cicada` — A projection whose `takes` panics for a type logs one warning for each contract of the type, not one each
  minute.

## 0.41.0 — 2026-12-25

### Added

- `cicada` — One dependency line. `cicada` has every other crate as a module behind a feature:
  `cicada = { git = "…", tag = "v0.41.0", features = ["app", "sqlite", "actors", "docker"] }` gives `cicada::app::App`,
  `cicada::actors::Flow` and `cicada::containers::Run`. The features are `app`, `tui`, `actors`, `containers`, `docker`,
  `objects`, `objects-aws`, `objects-azure`, `agents`, `client`, `axum`, `otel` and `test`; each turns on what it needs.
  `cicada::serde` and `cicada::schemars` are the versions Cicada uses. A line per crate keeps working
  ([choose the features](docs/how-to/install.md#choose-the-features),
  [move to it](docs/how-to/upgrading.md#one-line-for-every-crate), [ADR 0123](docs/adr/0123-one-dependency-line.md)).
- `typescript/` — A quickstart for the TypeScript package, `typescript/examples/quickstart`: one actor and one flow with a
  step, a sleep, a signal and a container, a worker and a script, which run against `cicada-server dev` in three
  commands. [The TypeScript guide](docs/guide/typescript.md) is now one page from install and a first node to tests
  and, in one place at its end, the limits: large integers, body and journal size, no browsers, what a leased turn
  cannot do and the two HTTP calls of each step. The README has a TypeScript section, and the consumer skill routes a
  TypeScript project to the guide and the example.
- `cicada` — Three macros write what every actor repeats: `#[cicada::actor_ref(type = "counter", message = CounterMsg)]`
  on the reference, `#[cicada::message]` on the enum of messages and `#[cicada::state]` on the state and the types
  inside it. A crate that uses them needs no `serde` or `schemars` of its own. The contract is that of the same type
  written by hand, which stays supported, so you can change a type without a new `VERSION`. The compiler refuses a
  message like `Add(i64)` and a reference with two fields, and says what to write. They are in the feature `macros`,
  which is on by default ([define an actor type](docs/guide/core.md#define-an-actor-type)).
- `cicada`, `typescript/` — A type can let its first message create the actor. Add
  `fn create_on_send() -> Option<CounterState> { Some(CounterState::default()) }` to its `impl Actor`, or
  `createOnSend: { count: 0 }` to its `defineActor`, and `send` no longer needs a `create` before it: from a node, a
  turn, HTTP or the command line. A type that does not say so behaves as before, and its contract keeps its hash. For a
  type that is registered already it is a changed contract: upgrade every node to this version first, then raise
  `VERSION` ([create an actor](docs/guide/core.md#create-an-actor),
  [ADR 0118](docs/adr/0118-a-message-can-create-its-actor.md)).
- `cicada`, `typescript/` — An actor type can have a retry policy, for each message whose sender gave none. Add
  `fn retry() -> RetryPolicy { RetryPolicy::exponential(5, Duration::from_secs(1), Duration::from_secs(60)) }` to its
  `impl Actor`, or `retry: { maxAttempts: 5, backoff: { … } }` to its `defineActor`. A policy of the sender wins, also
  `RetryPolicy::none()`. It is not part of the contract, so it needs no new `VERSION`. A type without one runs such a
  message once, as before. With workers over HTTP, upgrade every server first ([retry](docs/guide/core.md#retry),
  [ADR 0119](docs/adr/0119-a-type-has-a-retry-policy.md)).
- `cicada-containers` — Run a container in one call. Host `ContainerActor::generic(DockerRuntime::new(), settings)`,
  then write `step.container("scan", Run::image("alpine:3").cmd(["echo", "hello"])).await?` in a flow, or
  `Containers::new(&system).run(run).await?` in host code. Both wait for the end and return it, and the container is
  removed. `containers.run` also deletes the container's actor, or says in the log why it stays. A run that is
  cancelled, or fails, stops its container before it ends. The ready-made job, of the type `cicada.container`, runs any
  image until you list them with `images` ([run a container in one
  call](docs/guide/containers.md#run-a-container-in-one-call)).
- `cicada-server` — The stock server: a node that needs no Rust. `cicada-server dev` starts it in an empty folder, with
  the HTTP API, the ready-made actors, the routes of flow runs and the container job `cicada.container`; your workers,
  in TypeScript for example, register their types over HTTP. `CICADA_FLOWS` names the flows that `cicada.flow-runs`
  lists, `CICADA_CONTAINER_IMAGES` the images that may run, and `CICADA_OPERATOR_TOKEN` and `CICADA_WORKER_TOKEN` are
  the tokens of `serve`. `images/server` has its Dockerfile and compose files, on SQLite or PostgreSQL; no image is
  published ([the stock server](docs/guide/server.md)).
- `cicada-app` — `App::auth_help(text)`: what `serve` tells its user when it has no auth, in place of the names of
  methods of `App` ([authentication](docs/guide/app.md#authentication)).
- `cicada-actors` — `Target::on_cancel(message)` says with a request which message stops its work:
  `Target::child(&job, &initial).on_cancel(JobMsg::Stop)`. A run that is cancelled, or fails, sends it once to each such
  request without a reply, waits for the replies and then runs your `on_cancel`
  ([stopping the work of a request](docs/guide/actors.md#stopping-the-work-of-a-request),
  [ADR 0116](docs/adr/0116-a-container-in-one-call-and-a-request-that-is-stopped-with-its-run.md)).
- `cicada-containers` — `ContainerEnd::success()` is true when the program exited with 0, and `into_success()?` passes
  any other end on as a permanent error with the last lines of the log.
- `typescript/` — The npm package `@helico-tech/cicada`, a client of the HTTP API for Node 26 without dependencies:
  create, send, `sendAndWait`, read, list, wait for an outcome or a state, and follow changes. A send is safe to repeat,
  errors have classes, and integers beyond a `number` are `bigint`. A `NaN`, an infinity or half a surrogate pair in
  what you send is a `TypeError`: `JSON.stringify` would make the first two `null`. Each release has it as
  `cicada-typescript-vX.Y.Z.tgz`, which `npm install` takes ([install](docs/guide/typescript.md#install)).
- `typescript/` — `@helico-tech/cicada/worker` runs actors written in TypeScript on a node, over HTTP. `t` describes a
  state or a message once and gives its JSON Schema, its check and its type; `defineActor` makes an actor type of them,
  whose handler changes `turn.state` and can do all that a node takes from a worker: send, create, cancel, watch, stop
  and control other actors. `counter.ref("a")` is a typed reference for the client and for the turns of
  other actors, which check what they send to it and create it with. `Worker` runs 16 turns at once by default, renews
  leases and retries reports. At a stop it gives the running handlers 30 seconds to end. It passes every rule of the
  referee, which runs it in the gate
  ([write an actor in TypeScript](docs/guide/typescript.md#write-an-actor-in-typescript)).
- `typescript/` — `@helico-tech/cicada/testing` has `testTurn`, which runs one turn in a test without a node and gives
  the state and what it sent, created and watched ([test a turn](docs/guide/typescript.md#test-a-turn)).
- `typescript/` — `@helico-tech/cicada/testing` has `testFlow`, which runs a flow in a test without a node, on a clock
  that the test moves: `run.step("welcome").fails("smtp down").thenReturns(…)` scripts a step, `run.advance("1m")` moves
  the clock, `run.signal(…)` sends a signal and `await run.result()` gives the end. It is the real engine, replay
  included, and a step that is not scripted fails the test with its name. `startDevNode` starts `cicada-server dev` on a
  free port with a store in a temporary folder, and stops it and removes the folder at the end
  ([test a flow, and run a node in a test](docs/guide/typescript.md#test-a-flow-and-run-a-node-in-a-test)).
- `typescript/` — `@helico-tech/cicada/flow` runs durable flows written in TypeScript. `defineFlow` makes one of an
  `async` function: `step.run`, `step.all`, `step.sleep`, `step.signal`, requests to actors and to other flows, retries
  and a cleanup, with the types of what each step gives. Host it with `new Worker({ flows: [signUp] })`. It has the
  state and the messages of a flow in Rust, and passes the same cases
  ([write a flow in TypeScript](docs/guide/typescript.md#write-a-flow-in-typescript)).
- `typescript/` — A flow in TypeScript runs a container with
  `step.container("scan", { image: "alpine:3", cmd: [...] })` and takes a permit or a place of the ready-made pools
  with `step.takePermit`, `step.takePlace`, `step.release` and `cleanup.giveBack`. They send the messages of the steps
  in Rust, with the same ids, so a run that one engine started goes on in the other. A cancel stops and removes the
  container, and a grant that a pool sends a run that has no use for it goes back. A flow in TypeScript starts a flow
  in Rust as its child and awaits it, and a flow in Rust does the same with one in TypeScript
  ([containers, pools and the other language](docs/guide/typescript.md#run-a-container)).
- `typescript/` — `testFlow` scripts what the steps of containers, pools, requests and child flows give:
  `run.step("scan").returns({ code: 0, logs: "hello\n" })`
  ([script a container, a pool or another flow](docs/guide/typescript.md#script-a-container-a-pool-or-another-flow)).
- `typescript/` — `cicada.watch(watcher, target)` sets a watch.
- `typescript/` — `cicada-ts gen` writes typed actor references from the contracts of a node or of a folder, so that a
  wrong message name or payload does not compile
  ([typed actors](docs/guide/typescript.md#typed-actors)).
- `typescript/` — `cicada.flow(flow, key)` starts, signals, cancels, retries and awaits a run of a flow over the routes of
  `/flows`, for a flow written in TypeScript or in Rust: `await run.start(input)`, `await run.signal("approval", true)`,
  `await run.result({ timeoutMs })`, which gives done with its output, cancelled, or failed with its reason. A start of
  a run that exists attaches to it, and `result` has a deadline and a `WaitTimeoutError`. `defineFlow` takes `signals`,
  and the compiler checks the input and each signal value against it. `cicada-ts gen` writes a constant for each flow
  contract, `flowsSignUpFlow`, with the types of its input and output. The wire types of the routes are in `wire`, from
  `docs/openapi-flows.json` ([run a flow from a client](docs/guide/typescript.md#run-a-flow-from-a-client)).
- `cicada-agents` — `Transcript::oversized_file` and `MAX_TRANSCRIPT_BYTES`: whether a run's transcript came from the
  stored log because its file was too large. Over HTTP a `notice` event says it.
- `cicada-actors` — `PermitsMsg::Withdraw` and `PlacementMsg::Withdraw` end the request of a flow run wherever it is,
  and are always answered. `Step::reply_to(&request)` gives the route they take. Code that uses `acquire_with` or
  `ask_with` should send `Withdraw` where its cleanup sends `Cancel`
  ([ADR 0111](docs/adr/0111-a-flow-withdraws-its-request-from-a-pool.md)).
- `cicada-app` — `serve --max-body BYTES` (`CICADA_MAX_BODY`) sets the largest request body, 1 MiB by default. Raise it
  when workers over HTTP report large turns: a report over the limit gets a 413, and its message fails after five tries.
- `cicada-app` — `HttpContext::refuse_web_pages(router)` keeps web pages out of the routes a host merges on a node with
  tokens. Put a dashboard without a login behind it: listening on loopback alone does not keep a web page out.
- `cicada-app` — `send --wait[=5s]` waits for the message's outcome, 30 s by default. It prints `message ID done`, or
  exits 1 with the reason of a failed message or because the time ran out.
- `cicada-app` — `send --create[=STATE]` creates the actor first when it does not exist, with the state `{}` by default.
  An actor that exists is left alone.
- `cicada-actors` — `step.all("fetch", calls)` runs up to 100 calls of a flow at the same time, in one turn, and returns
  their values in order. `step.both` runs two calls of different types. Each call has its own key, journal entry and
  attempts. A node that stops while one runs makes all of them again
  ([calls side by side](docs/guide/actors.md#calls-side-by-side)).
- `cicada-actors` — `step.run_with("webhook", StepOptions::new().retry(policy), call)` gives one step its own retry
  policy in place of `Flow::retry()`. `step.all_with` and `step.both_with` do it for calls side by side ([a retry policy
  for one step](docs/guide/actors.md#a-retry-policy-for-one-step)).
- `cicada` — `RetryPolicy::fixed(attempts, delay)`, `RetryPolicy::exponential(attempts, first, max)` and
  `RetryPolicy::none()` return a policy, not a `Result`. A value out of range becomes the nearest allowed one. `new` and
  the `Backoff` constructors still refuse it ([retry](docs/guide/core.md#retry)).
- `cicada` — `HandlerError::context("charging order 7")` puts a text in front of an error's reason. The error stays
  inside and stays permanent, so a step's error with a context still ends its flow run at once.
- `cicada-actors` — A flow waits for a value from outside, such as a person's approval: `step.signal("approval")`, or
  `step.signal_timeout` with a deadline. `run.signal("approval", &value)` on the handle sends it, from a node or over
  HTTP; `FlowMsg::signal` makes the message for an actor's turn. A signal may come before the wait. One that does not
  fit the flow's type is dropped, and the open wait in the run's state says why
  ([signals](docs/guide/actors.md#signals-waiting-for-a-person)).
- `cicada-actors` — `run.retry()` runs a failed flow run again from the step that failed, after you deployed a fix: the
  steps that worked are not called again. An actor sends `FlowMsg::Retry`. A run refuses it with the reason when it was
  cancelled, when its cleanup saved something, or when it saved something after the failed step and then passed that
  step's error on. Without a failed step to go back to, the retry runs the code again over the saved steps. An actor
  that started the run gets its outcome a second time ([retry a failed run](docs/guide/actors.md#retry-a-failed-run)).
- `cicada-actors` — `run.retry()` on a flow run that failed because a child run failed reaches that child: it goes on at
  the step that failed, and then the parent goes on. A child of a child too. When the child cannot be retried, the
  parent's failure names it and says why. A child that was deleted starts again from the same input
  ([retry a run whose child failed](docs/guide/actors.md#retry-a-run-whose-child-failed)).
- `cicada-actors` — A retry also goes back over waits that ended after the failed step. The signals and replies that
  they took stay, so nobody has to send them again.
- `cicada-actors` — A flow run that fails logs a warning with the run, the step and the reason, after the one of the
  step's last attempt.
- `cicada-actors` — An ended flow run that cannot be retried gives back the permit or place that a pool grants it late,
  also for a request of its own. The pool used to keep it for the run.
- `cicada-actors` — `FlowRun::start(&api, input)` gives a `FlowHandle`: `run.result(timeout)` awaits the run's end and
  gives its output, `run.cancel()` stops it and `run.status()` reads it. `FlowRun::handle(&api)` gives one for a run
  that somebody else started. It works with an `ActorSystem` and with an `ActorClient` alone
  ([start a run and await its result](docs/guide/actors.md#start-a-run-and-await-its-result)).
- `cicada`, `cicada-client` — The trait `ActorCalls`: create, send, watch, `read_state` and `delete`, on `ActorSystem`,
  `ActorClient` and `HttpActorApi`. The `ensure` of the dead letters, scheduler, permits and placement takes it, so a
  set-up script needs only an `ActorClient` ([the actor API](docs/guide/core.md#the-actor-api-of-start-up-code)).
- `cicada` — `ActorApiError::TimedOut`: the time given to a wait, such as the result of a flow run, ran out.
- `cicada`, `cicada-client` — Wait for what happened, on `ActorSystem` and on `ActorClient`:
  `send_and_wait(&counter, CounterMsg::Add { amount: 1 }, timeout)` sends and gives how the message ended,
  `wait_outcome(&id, timeout)` does it for a message that is sent already, and `wait_state(&counter, timeout, until)`
  waits for a state. Time that runs out is `ActorApiError::TimedOut`. After that error a `send_and_wait` may still have
  sent its message; the text names its id
  ([wait for an outcome or a state](docs/guide/core.md#wait-for-an-outcome-or-a-state)).
- `cicada-actors` — `FlowRuns::named("flows.onboarding")` and `.flow_named(…)` list the runs of flows by type name, for
  flows your host has no Rust type of, such as those of a worker in another language. They mix with `of` and `flow`
  ([list the runs](docs/guide/actors.md#list-the-runs)).
- `cicada`, `cicada-app` — `Projection::external_sources` names the sources of a projection that another program hosts.
  An `App` starts with them, and still refuses any other source that no `App::host` names. A name there that is not one
  of the `sources` fails the start of the node. The default is none
  ([projections in an app](docs/guide/app.md#projections-in-an-app)).
- `cicada-sandbox` — `cicada-sandbox door` says on stderr where it listens, so `--listen 127.0.0.1:0` can take a free
  port and you can read which one it got.
- `cicada-containers` — `DockerRuntime::new()` never fails: it looks for Docker at its first call. A host that builds it
  in `main` starts while Docker is stopped, and its other commands work. `connect()` still fails at once
  ([connect to Docker](docs/guide/containers.md#connect-to-docker)).
- `cicada-containers` — `ContainerRuntime::has_label(name, &label)` says whether a container carries a label, or `None`
  when it is missing. The default asks `list` and `inspect`.
- `cicada-app` — `myapp dev` starts a node for one developer, without a setting: on `127.0.0.1:8080`, with its store in
  `./.cicada/dev.db` and without tokens. A state or message type that changed no longer needs a higher `VERSION` there:
  the new contract replaces the stored one, with a warning. `dev --reset` starts on an empty store. `serve` is as strict
  as before, and its errors now name `dev`
  ([start a node while you develop](docs/guide/app.md#start-a-node-while-you-develop)).
- `cicada-app` — `HttpContext::dev` tells a host that the node runs as `dev`, so that it can leave its own login out.
- `cicada`, `cicada-client`, `typescript/` — A worker over HTTP, in Rust or TypeScript, starts against a `dev` node
  with a changed contract too: save, let it start again, and the node takes the new contract with a warning. `GET
  /types` of such a node has `"replacesContracts": true`. Against `serve` a worker is refused as before
  ([TypeScript](docs/guide/typescript.md#write-an-actor-in-typescript), [ADR
  0114](docs/adr/0114-dev-starts-a-node-for-one-developer.md#workers-over-http)).
- `cicada` — `ActorSystemBuilder::replace_contracts()` lets a node start with a contract that conflicts with the
  registered one, and take such a contract from `register_contract` and `PUT /types/{name}`. Use it only on a store
  without data to keep.
- Outcomes with the newest first: `GET /outcomes?order=desc`, `newest_first()` on the `OutcomesQuery` of `ActorSystem`
  and `ActorClient`, `order: "desc"` in the TypeScript client and `cicada get outcomes --desc`. The default stays the
  oldest first ([list outcomes](docs/guide/http.md#list-outcomes), [ADR 0115](docs/adr/0115-outcomes-newest-first.md)).
- The outcomes of one actor: `GET /outcomes?address=order/7`, `address(…)` on `OutcomesQuery`, `actor` in the TypeScript
  client and `cicada get outcomes --address order/7`. A prefix also gives those of `order/71`. "The last ten outcomes of
  this actor" is one page now ([list outcomes](docs/guide/http.md#list-outcomes),
  [ADR 0117](docs/adr/0117-outcomes-of-one-actor.md)).
- `cicada`, `cicada-axum` — A duration in a request may be `"30s"` or `30000`, next to `"PT30S"`: the `delay` of a send,
  the backoff of a `retry` and the `age` of a `retention`. The API's schema promised it for the policies, and the node
  answered `400`. Units are `ms`, `s`, `m`, `h` and `d`; answers and the store keep ISO-8601. `time::parse_duration` and
  `time::serde_duration` read the short form too, so a state or message of yours that uses them does. Nodes before
  0.41.0 refuse the new forms ([send over HTTP](docs/guide/http.md#http-api)).
- `cicada-app` — `send --delay` takes `5s` as well as `PT5S`.
- `fixtures/` — `status.json` has the call `readState` under `actorApi`, with the success status of reading an actor.
- `fixtures/` — The rules of the flow engine as data, for a second engine in another language: `flows.json`, with 387
  cases under 25 rules, a sixth file in `cicada-fixtures-vX.Y.Z.tar.gz`. Each case is one turn of a flow: its state, a
  message and the results of its calls go in, and the new state and the effects come out. The Rust engine runs them all
  ([cases for a flow engine](docs/flow-cases.md)).

- `cicada-actors`, `cicada-app` — Flow runs over HTTP and on the command line. Turn on the feature `http` of
  `cicada-actors`, add `.routes(cicada_actors::flow_routes)` to your `App`, and
  `PUT /flows/flows.onboarding/user-42` with `{"input": …}` starts a run, `GET` with `?wait=30s` returns its output, and
  three more routes signal, cancel and retry it. The commands are `run flows.onboarding/user-42 --input JSON --wait`,
  `get run`, `signal run`, `cancel run` and `retry run`. A `worker` token is enough for all of them. The routes are
  described in `docs/openapi-flows.json` ([flow runs over HTTP](docs/guide/http.md#flow-runs-over-http),
  [on the command line](docs/guide/app.md#flow-runs-on-the-command-line),
  [ADR 0122](docs/adr/0122-routes-for-flow-runs.md)).
- `cicada-app` — `App::routes(|system| router)` merges routes of your own next to the API behind its token check, where
  each needs an `operator` token. Routes merged in `App::http` have no token check
  ([authentication](docs/guide/app.md#authentication)).
- `cicada-client` — `ActorClient` has `start_run`, `get_run`, `wait_run`, `signal_run`, `cancel_run` and `retry_run`, by
  address and JSON. With the flow routes on the server, `status`, `result` and `retry` of a `FlowHandle` work with a
  `worker` token.
- `cicada-containers` — The stored log of a container has a cap, 100,000 lines or 64 MiB of text by default:
  `stored_log_lines` and `stored_log_bytes` of `ContainerSettings` and of `ArchiveSettings`. A log that reached it says
  so in the end's `outputs.logCut` and in `LogEnd::cut`.
  The same cap bounds what the actor reads of the log after the end, also lines that the store drops, such as the
  `delta` events of an agent run.
- `examples/`, `docs/` — A quickstart and a tutorial in Rust. `examples/examples/quickstart.rs` is one file with an actor,
  a flow of a step that fails once and is tried again, a message, a sleep and a container step, and its tests on virtual
  time; run it with `cargo run -p cicada-examples --example quickstart -- dev`. [The tutorial](docs/tutorial.md) takes
  ten minutes from one dependency line to that program, with the output of every command. The README now opens with the
  quickstart's code and the three commands that run it, and the tutorial is the first page that the docs and the
  consumer skill route a new reader to.

### Changed

- **BREAKING** `cicada` — The core is the crate `cicada-core`, which `cicada` re-exports. Code and dependency lines stay
  as they are. No compiler tells you of these two: a log filter on a module of the core, such as
  `cicada::runtime=debug`, becomes `cicada_core::runtime=debug`, while `cicada=debug`, `cicada::turns` and the targets
  of the other crates, such as `cicada_actors::flow`, stay; and a `[patch]` of `cicada` must patch `cicada-core` too
  ([upgrading](docs/how-to/upgrading.md#one-line-for-every-crate)).
- **BREAKING** `cicada` — A send that is refused is an error: `system.send(&counter, msg).await?` stops when the actor
  does not exist, and says which one and what to do. It used to give `Ok(SendResult::NoSuchInstance)`, so the line looked
  finished and did nothing. `ActorSystem::send`, `send_with` and `send_to` return a `SendReceipt`, `create`,
  `create_with` and `watch` a `bool`, and all of them an `ActorApiError`, as over HTTP. Lines that only use `?` stay as
  they are, but **a refusal that went unseen now stops your code**. In place of `SendResult::Accepted(m)` use the
  receipt, in place of `CreateActorResult::Created` and `WatchResult::Created` `true`, and for an absent actor match
  `Err(ActorApiError::NoSuchInstance(_))`. The raw `send_message` and `create_actor` stay, `set_watch` is the raw
  `watch`, and the compiler warns when their answer is ignored. `TestActors::create` returns a `bool`
  ([upgrading](docs/how-to/upgrading.md#upgrade-to-0410)).
- **BREAKING** `cicada-app` — `run` and `signal` are built-in commands. A command of your own with one of these names, in
  `App::command`, makes the binary exit with code 2 on every command line: give it another name, such as `launch`
  ([upgrading](docs/how-to/upgrading.md#upgrade-to-0410)).
- **BREAKING** `cicada-actors` — `SchedulerMsg::Update` has the new field `clear_retry`, and `cicada.scheduler` a new
  contract, version 2. Add `clear_retry: false` where you build an `Update` by hand. `Scheduler::ensure` with a state
  without `retry` now takes an old policy away, so the deliveries follow the retry policy of the target's type; before,
  it asked for one run. For one run, set `state.retry = Some(RetryPolicy::none())`.
- **BREAKING** `cicada` — `TurnFailure` and `api::leases::TurnReportView::Failed` have the new field `default_retry`. Add
  `default_retry: None` where you build one by hand, in a `TurnSource` of your own or a test, and `..` where you take one
  apart. `TurnFailure` is `PartialEq` but no longer `Eq`.
- **BREAKING** `cicada` — `api::TypeView` and `api::RegisterTypeRequest` have the new field `create_on_send`. Add
  `create_on_send: None` to a literal of either.
- **BREAKING** `cicada` — `TurnSource::list_types` returns a `SourceTypes`. In a source of your own, return
  `SourceTypes { types, replaces_contracts: false }` in place of `types`; one that wraps another source passes on what
  that gives. `cicada::api::TypeListView` has the new field `replaces_contracts`.
- `cicada`, `typescript/` — The error of a worker that stops because its contract was replaced says so, and to start it
  again with the current code.
- **BREAKING** `cicada`, `cicada-client` — `outcomes` of `ActorSystem` and `ActorClient` takes one `&OutcomesQuery`, in
  place of the status, prefix, since, cursor and limit. Write
  `outcomes(&OutcomesQuery::new().prefix("order/").status(OutcomeStatus::Failed))` for
  `outcomes(Some(OutcomeStatus::Failed), "order/", None, None, None)`
  ([upgrading](docs/how-to/upgrading.md#upgrade-to-0410)).
- **BREAKING** `cicada-client` — `ActorClient::wait_state(&r, timeout, until)` takes the longest time to wait in place of
  the time between two reads. A call with a short interval still compiles and then gives up early: pass the time you
  gave to your own `tokio::time::timeout`, and remove that. It returns the value itself, not an `Option`, and an
  `ActorApiError` in place of a `ClientError`: an actor that does not exist is `NoSuchInstance`
  ([upgrading](docs/how-to/upgrading.md#upgrade-to-0410)).
- `cicada-containers` — The compiler warns when a `ContainerEnd` is not used (`#[must_use]`), as a failed container is an
  end too: ask `success()` or call `into_success()?`.
- **BREAKING** `cicada-actors` — `JournalEntry::Send` has a new field `on_cancel`. Add it, or `..`, to a `match` or a
  literal that names every field.
- **BREAKING** `cicada-containers` — The container actor removes a container and its job's networks at its end, when the
  container never started, or when its outputs and its log up to the cap are in the store and the tail of its log is in
  the end. It used to stay until `Remove`. To keep every ended container, add `settings.remove_on_end = false;`. The
  rest of a log that was cut at the cap goes with the container. After `runtimeErrors`, outputs that could not be
  collected, or a log whose tail could not be read and that is not whole in the store, the container still stays until
  `Remove`. Without a store only the tail of the log is kept, and the outputs folder of a job goes with the container;
  the actor warns once in the log when such a job starts
  ([removal at the end](docs/guide/containers.md#removal-at-the-end), [upgrading](docs/how-to/upgrading.md#upgrade-to-0410)).
- **BREAKING** `cicada-containers` — A turn of a container actor may take one hour by default, whatever the node's
  `--max-turn` is, so the first run of a large image works without a setting. If your `--max-turn` is above one
  hour, set the job's `MAX_TURN` to it; `const MAX_TURN: Option<Duration> = None;` keeps the node's limit
  ([upgrading](docs/how-to/upgrading.md#upgrade-to-0410)).
- **BREAKING** `cicada-containers` — The container actor checks its prefix label before it adopts, starts, reads, stops
  or removes a container, and leaves one without it alone. A `ContainerRuntime` of your own must keep a spec's labels,
  and find containers by them in `list` or implement `has_label`. Containers made before 0.22.1 carry no label: remove
  them by hand
  ([upgrading](docs/how-to/upgrading.md#upgrade-to-0410)).
- **BREAKING** `cicada-actors` — A flow can handle the error of its own step. Once a step's attempts are used up, or at
  once for a permanent error, `step.run` returns the error, and a flow that handles it goes on. `?` fails the run as
  before. An `Err` now always means that the step failed; a step that has just run no longer returns one. Check code
  that ignores a step's error, such as `let _ = step.run(…)`, `.ok()` or `unwrap_or`: the run failed there before and
  goes on now ([when a step fails](docs/guide/actors.md#when-a-step-fails),
  [ADR 0113](docs/adr/0113-flows-caught-errors-signals-parallel-steps-step-retry-and-run-retry.md)).
- **BREAKING** `cicada-actors` — The closure of `step.run`, `step.all` and `step.both` may return any error type, so
  `step.run("charge", |key| payments.charge(order, key))` works as it is. A closure that names no error type no longer
  compiles (E0283, "type annotations needed"): write `charge(&key).await` for `Ok(charge(&key).await?)`, and
  `Ok::<_, HandlerError>(value)` where a body with several `?`, or with none, ends in `Ok(value)`. The table in
  [upgrading](docs/how-to/upgrading.md#upgrade-to-0410) has each case.
- **BREAKING** `cicada` — The reason of a permanent failure holds its causes, as that of an ordinary one does:
  `HandlerError::permanent_from(e)` used to record the message of `e` alone. Check code that compares such a reason.
- `cicada-actors` — A step of a flow that failed for good is a warning in the log, also when the flow handles its error.
- **BREAKING** `cicada-actors` — The contract of every flow type changes: the journal has the new entries `stepFailed`
  and `signal`, there are the messages `Signal` and `Retry`, and `FLOW_VERSION` is 3. Once a new node has started, older
  nodes claim no turns of flows; saved runs replay. Record your contract snapshots again with
  `CICADA_UPDATE_CONTRACTS=true`, and add arms for `JournalEntry::StepFailed`, `JournalEntry::Signal`, `FlowMsg::Signal`
  and `FlowMsg::Retry` to an exhaustive `match`. A struct literal of `FlowState` needs the new fields `tries`,
  `signals`, `main_failed`, `failed_step` and `retries`: end it with `..FlowState::new(input)`. One of `FlowReply` needs
  `retry: false`. See
  [upgrading](docs/how-to/upgrading.md#upgrade-to-0410).
- **BREAKING** `cicada-actors` — `FlowRun::start` returns a `FlowHandle` instead of a `bool`. Where you used the `bool`,
  add `.created()`.
- **BREAKING** `cicada`, `cicada-client` — `ActorApi` extends the new trait `ActorCalls`, which has `create_actor_with`,
  `send_message`, `watch` and the new `read_state` and `delete_actor`. Split your own `impl ActorApi` in two. Code that
  makes one of these calls on an `HttpActorApi` itself adds `use cicada::ActorCalls;`. Hooks stay as they are. See
  [upgrading](docs/how-to/upgrading.md#upgrade-to-0410).
- **BREAKING** `cicada-app` — A node with `--no-auth` answers `403` to a request that may come from a web page: a `Host`
  such as `node.example.com`, an `Origin` that is not the node, or a cross-site `Sec-Fetch-Site`. `localhost`, IP
  addresses, names without a dot and names under `.internal` pass. If you call such a node by another name, pass
  `--allowed-hosts node.example.com` or set `CICADA_ALLOWED_HOSTS`
  ([ADR 0112](docs/adr/0112-a-node-without-tokens-refuses-web-pages.md)).
- **BREAKING** `cicada-app` — `dev` is a built-in command. A binary whose own command is named `dev` exits with code 2:
  rename the command. `node_command` answers yes for `dev`.
- **BREAKING** `cicada-app` — `serve` and `worker` log every failed turn, on one line with the actor, the message, the
  reason and whether it is tried again. You no longer add a `TurnLog`: remove your `.observe(TurnLog)`, or every line
  comes twice. The lines your handlers log now carry the span `turn{actor msg}`; a span observer of your own still wins.
  Turn the log off with `App::quiet_turns()`, `--turn-log off` or `CICADA_TURN_LOG=off`
  ([the turn log](docs/guide/app.md#the-turn-log)).
- **BREAKING** `cicada` — `TurnLog` logs `turn done` at `debug` instead of `info`, and a turn that failed for good as
  `turn failed, not retried: <reason>`. Set `RUST_LOG=info,cicada::turns=debug` to keep the lines of turns that end
  well, and change a filter on the old text. The node's own line about a message that does not decode is `debug` too, as
  the turn log has it: a node you build without `TurnLog` adds `.observe(TurnLog)` to see it
  ([upgrading](docs/how-to/upgrading.md#upgrade-to-0410)).
- `cicada-containers` — A container job whose runtime or output store does not answer logs a warning at the first error
  in a row, not only when it gives up, and always one when it gives up, also when a step was cut off too often. The
  deletion of stored outputs after `output_retention` warns at the first error instead of at `max_errors`. Every
  warning of the container actor is one line, also when the error has several.
- `cicada-app` — The operator commands use `http://127.0.0.1:8080` when no `--server`, `CICADA_SERVER` or context names
  a server. They used to stop with `no server: …`; a script that relied on that names its server. `CICADA_TOKEN` is not
  sent there: pass `--token` or name the server. The commands of a host still need a server, and `worker` a store or a
  server.
- **BREAKING** `cicada-actors` — An `Update` of a scheduler with the schedule it already has leaves the armed tick
  alone. It no longer repairs a chain whose tick was purged or cancelled, and the deliveries keep their correlation id.
  Send `Start` for either; `Scheduler::ensure` does.
- **BREAKING** `cicada-actors` — The contracts of `cicada.permits` and `cicada.placement` change, to version 2: once a
  new node has started, older nodes claim no turns of the pools. An exhaustive `match` on `PermitsMsg` or `PlacementMsg`
  needs an arm for `Withdraw`. See [upgrading](docs/how-to/upgrading.md#upgrade-to-0410).
- **BREAKING** `cicada-agents`: `Transcript` is a struct that implements `Stream`, not an alias of a boxed stream.
  Reading it is unchanged. Code that names `Pin<Box<dyn Stream<…>>>` for it writes `Transcript`, or boxes it with
  `Box::pin`; code that made a `Transcript` of its own, as in a test, takes any `Stream` of the same items instead.
- **BREAKING** `cicada-agents` — A run's door gets 512 MiB of memory by default instead of 256 MiB. The contracts name
  the default, so `AGENTS_VERSION` is 7 and the versions of your agent run, container and door types rise by one: record
  their contract snapshots again with `CICADA_UPDATE_CONTRACTS=true`. A catalog that sets the door's `memoryBytes`
  keeps its value; raise it to 536870912, or leave it out.
- **BREAKING** `cicada-agents` — The catalog has a section `door` with the door's `image`, `egressNetwork` and
  `limits`. In your catalog, move `llm.image` and `llm.egressNetwork` there, and `llm.doorLimits` to `door.limits`; a
  catalog with one of them under `llm` does not load, and the error says where they went. A host that runs only
  `command` specs needs `door` and no `llm`, so a `claudeCode` spec is refused there with `llm.missing`. In Rust,
  `CatalogConfig::door` is a `DoorConfig`, `LlmConfig::new` takes no image and network, and `ResolvedLlm::new` takes
  the `DoorConfig` first; `ResolvedLlm::door_only` is new. See
  [upgrading](docs/how-to/upgrading.md#upgrade-to-0410).
- `cicada-sandbox` — The door counts a message request from its start, at an estimate of its input (one token per 4
  bytes of its body, without inline base64 data), until its answer reports its own. So `usage.json` holds the requests
  under way, and a budget that several requests at once would pass refuses the next one sooner. Rebuild your door image.
- **BREAKING** `cicada` — A message variant written by hand that holds a number or a list, such as `Add(i64)` or
  `Add(Vec<String>)`, fails the start of the node and says what to write: `Add { value: i64 }`. serde could not write
  such a message, so every send of it failed. A variant that holds a `String` or a `bool`, an `Option` of either or an
  `Option` of an object still fails at its first send only; `#[cicada::message]` refuses it when it compiles.
- **BREAKING** `cicada` — A turn of a worker over HTTP that watches fails when its actor's type takes no `Failed` or no
  `Stopped`, and the error says so. The watch was set before, and the actor failed at its first notification. Add both
  messages to the type; the workers in Rust and TypeScript refuse such a watch themselves
  ([ADR 0038](docs/adr/0038-completing-leased-turns.md)).
- **BREAKING** `cicada` — `time::serde_duration` reads only a format that describes itself, such as JSON. A type of
  yours that uses it no longer decodes from bincode or postcard.
- `cicada` — A message that reaches the claim limit gives one warning, that of `TurnLog`, which an `App` has by default.
  A node you build without `TurnLog` logs it at `debug` only: watch the actor, or add `.observe(TurnLog)`.
- `cicada-test` — `CICADA_UPDATE_CONTRACTS=true` also rewrites a contract snapshot in which only a description changed.
  It kept the old text until you deleted the file. Without the variable such a change still passes.
- **BREAKING** `cicada-containers` — `CONTAINER_VERSION` is 1: `OutputsReport` has the new field `log_cut`, and
  `ContainerState` has `log_lines_read`, `log_bytes_read` and `log_cut`. Raise the `VERSION` of your types whose
  messages or state hold a `ContainerEnded` or a `ContainerEnd`, and add the fields to struct literals. An `OutputStore`
  of your own stores `LogPage::cut` and gives it with the new `bytes` in `log_end`; `LogEnd::new` takes the bytes as its
  third argument. `check_output_store` checks both.
- **BREAKING** `cicada-containers` — A `Remove` sent while the actor collects the outputs ends the collection. The
  end then says so in its `outputs`. Send `Remove` after the end to keep all outputs. A `Stop` still collects them all.

### Fixed

- `cicada-server` — A token in `CICADA_OPERATOR_TOKEN` or `CICADA_WORKER_TOKEN` that is not ASCII stops the start, with
  an error that names the variable. The server started with it, and then answered every request that had it with a 401.
- `typescript/` — A flow run that fails on a step that has no entry in its journal, such as a container step with an id
  that is too long, after the code caught a failed step, keeps that failed step as its `failedStep`, as the Rust engine
  does. A `retry` goes back to it.
- `cicada-axum` — A node refuses an integer up to 1,024 below -2^63 where the schema has a `minimum` of -2^63, as
  `t.int64()` of the TypeScript package has. It used to take it and round it to -2^63.
- `cicada-client` — A successful answer that is not UTF-8 is a `ClientError::Body`, as in the TypeScript client. Its
  broken bytes used to become U+FFFD, so a state you read could differ from the stored one. A change stream ends with
  `ChangeStreamError::Malformed` at any line that is not UTF-8.
- `cicada-app` — The terminal UI says with a `+` after the count, as in `actors(all)[1000+]`, that the list of actors,
  messages or turns, a mailbox or the messages that a message caused has more rows than it shows.
- `cicada`, `cicada-axum` — During a rolling upgrade, an old node no longer refuses what only the new version of a type
  takes. Once a newer contract replaced its own, it checks creates and sends of the type like a node without it: by the
  registered contract, not with its old decoder. A new message or field sent to it is stored, and a new node runs it. It
  used to answer `422`. Raw JSON that your code sends through an old node is then no longer decoded there: a wrong value
  fails in its turn. The old node logs the change once per type
  ([roll out a changed type](docs/how-to/upgrading.md#roll-out-a-changed-type),
  [ADR 0121](docs/adr/0121-a-replaced-host-checks-like-a-node-without-the-type.md)).
- `cicada-app` — Stored text can no longer drive the operator's terminal. Tables, the lines of `send`, `retry` and the
  other commands, the `error:` line and the TUI's listings show control characters escaped, such as `\u{1b}[2J`. Before,
  a message id or an error with an escape sequence could erase or forge rows. A host that colours its own error text now
  sees the codes in it. JSON and YAML hold the same values as before.
- `cicada-actors` — A scheduler no longer skips a slot when a `Start` or an `Update` with a changed schedule, such as
  those of `Scheduler::ensure` at a boot, was sent before the slot and handled after it. The slot delivers once and the
  next one follows the current schedule.
- `cicada-actors` — A supervisor whose restart window is too long to add to a time, such as `Duration::MAX`, gives a
  child up at its limit. It used to count no restart and restart the child for ever.
- `cicada-actors` — A flow that takes or gives back a permit or a place (`take_permit`, `take_place`, `release`,
  `give_back`) survives a failed store call in the pool's turn: its messages have a retry policy of 7 attempts over 63
  seconds. The run used to wait for ever, and its cancel too.
- `cicada-actors` — The permit and the placement pool no longer free a grant from the queue because a store error kept
  its notice from the holder: the holder keeps it and the notice is sent again. A notice that is refused, or whose
  target is gone, frees it as before.
- `cicada-actors` — A flow run that gets a grant of a pool for a request it did not make gives it back. The request of a
  deleted run could be granted to a new run at the same address, and the pool then kept a holder that never released.
- `cicada-actors` — A run cancelled after its request for a permit or a place failed at the pool ends at once. It used
  to stay `cancelling` for ever. [Upgrading](docs/how-to/upgrading.md#upgrade-to-0410) says how to end a run that hangs
  there already.
- `cicada-actors` — The node-down monitor no longer reports every healthy node after a store outage of two minutes or
  more. A node is reported once two good samples in a row found it silent, so about ten seconds later than before. The
  first sample of a new monitor, and the first after a gap of two minutes, reports nothing.
- `cicada-actors` — A topic drops a subscriber that is gone also when it was created with it in its `TopicState`. Such
  a topic used to keep it and send to it at every publish, until the topic handled its first `Subscribe`.
- `cicada-containers` — Two container jobs whose prefixes nest no longer take over each other's containers: `ci-` with
  the key `build-7` and `ci-build-` with the key `7` name the same one. With another job's container there, the start
  ends `failed` as `notStarted`, and the reason says that the name is taken. `ContainerRuntime::create` fails with
  `Conflict` for such a container.
- `cicada-containers` — A container job ends when Docker does not answer or a pull takes longer than the turn limit.
  After 6 tries that were cut off, the job ends `failed` with the kind `runtimeErrors` and a reason that names the step
  and the limit; its container stays until `Remove`. The job used to hang without an end, and so did a flow that waited
  for it. A removal that is cut off keeps trying, and a store that does not answer no longer holds up the end
  ([a step that takes too long](docs/guide/containers.md#a-step-that-takes-too-long)).
- `cicada-containers` — A container removed by hand, whose name another job took, no longer gives its job the other
  job's progress, log or files. The job ends `missing`, or keeps its end with the taken name in `outputs.error` when
  only its outputs were still to be stored. A job without progress whose name went to a running container finds out when
  that container ends, or at a `Stop`, a `Remove` or its deadline. When the end says that the name is taken, the
  output retention deletes nothing.
- `cicada-containers` — `copy_out` counts 512 bytes of `max_read` for each folder below the path, so a container with a
  million empty folders no longer has them all read at the end and at every progress poll. With a `max_read` of a few
  KiB and many folders, raise it. `FakeRuntime` counts them too. An agent run that asks for changes keeps its patch and
  `end.json` with up to 10,000 folders in `/out`.
- `cicada-sandbox` — An agent run checks out of, and gives its changes back against, a mounted repository that another
  user owns. The run used to end `badInput` with `detected dubious ownership in repository`, on a Linux host and for a
  bare mirror on Colima: git did not pass the runner's trust in the mount on to the process that checks it. Rebuild
  your agent images to get the fix, as the runner is in them.
- `cicada-sandbox` — Nine large requests at once could take a run's door past its memory and kill it: the door read a
  body of up to 32 MiB before the request had one of its 8 places. It now takes the place first. A door that was killed
  also lost the cost of up to 8 requests under way; what they started at now stays in `usage.json`. Rebuild your door
  image to get both.
- `cicada-agents` — Opening the transcript of an ended run could take the node down: the agent writes
  `/out/transcript.jsonl`, and the node loaded it whole and built every line's JSON. A file over 32 MiB is now left
  unread and the events come from the stored log. Of each line only `seq` and `kind` are read, so an event nested too
  deeply for a JSON value, and one without a valid `time`, are now given instead of skipped.
- `cicada` — A bulk retry with a filter (`cicada retry messages --prefix`, `POST /messages/bulk-retry`) could send a
  message twice when the record of its first copy was gone, as with `Retention::REMOVE_ON_DONE`. The store now marks
  the failed message when it accepts the copy, and the filter skips marked ones, without a query per failure. Two
  calls at once send one copy. A retry by id sets the mark too and still sends a copy every time. Schema migration
  15 adds the column `outcomes.retried_by`; it is additive, but a 0.40.2 node cannot open the migrated database, and
  on PostgreSQL it locks the table `outcomes` while it runs, which running nodes wait for. See
  [upgrading](docs/how-to/upgrading.md#upgrade-to-0410).
- `cicada` — On PostgreSQL an actor with tens of thousands of descendants can be deleted, or stop, also when the
  database is not close by. The store removed the actors one by one, two round trips each, so a tree of 40,000 failed
  at the transaction's limit of 30 seconds with a round trip of 0.4 ms. It now removes them in parts of 1,000,
  and a parent that watches all its children no longer makes it slow. Many pending messages in the tree still cost a few
  round trips each.
- `cicada` — A node removes expired outcomes when it starts, and then every `sweep_interval`. It used to wait one
  interval first, an hour by default, so a node that was restarted more often never removed any and its store kept
  growing.
- `cicada` — A sweep of a long backlog gets done, and other work goes on meanwhile. A sweep now strips or removes at
  most 5,000 outcomes in one transaction, oldest first. It used to do all of them in one: on PostgreSQL a backlog that
  took more than 30 seconds failed at every sweep and only grew, and on SQLite every commit of the node, and its stop,
  waited for the whole sweep.
- `cicada` — A sweep no longer reads the hidden outcomes it stripped before, which stay until the retention ends. A
  sweep used to read them all, also with nothing to do. Schema migration 17 replaces the index it uses; it is
  additive, but a 0.40.2 node cannot open the migrated database. See
  [upgrading](docs/how-to/upgrading.md#upgrade-to-0410).
- `cicada` — A turn whose task panics after its handler no longer renews its lease for ever: the lease expires and the
  message runs again. No such panic is known.
- `cicada` — An actor whose messages use `Keep::Last` no longer slows down its own commits, and on SQLite those of every
  actor of the node: each commit read all the records the policy had hidden, for as long as the store keeps outcomes.
  Records hidden before the upgrade still count until they expire.
- `cicada` — Listing the outcomes of one actor no longer reads those of every actor. The terminal UI asks for them every
  2 seconds, which took 0.4 s on a SQLite store with 3 million outcomes. Schema migration 16 adds an index for it; it is
  additive, but a 0.40.2 node cannot open the migrated database. See
  [upgrading](docs/how-to/upgrading.md#upgrade-to-0410). On SQLite a listing of `failed` outcomes, also that of one
  actor, still reads the failures of all actors.
- `cicada` — On SQLite a read whose caller goes away, such as an HTTP request that is cut off, ends its transaction at
  once. It used to stay open until its connection was used again, and the write-ahead log grew until then.
- `cicada-test` — `TestActors::advance_time_by` runs more than 10,000 turns in one call. The limit that finds an actor
  sending to itself without a delay now counts per due time, not over the whole call.
- `cicada-app` — The terminal UI shows the newest outcomes of an actor, and in `:outcomes`. With more than 1,000 it showed
  the oldest 1,000, without a word. A `+` after the count, as in `outcomes[1000+]`, says that there are more.
- `cicada` — A projection no longer stores the rows of a deleted actor for one created again at the same address. That
  could happen when `rows` was still running and both were created at the same time by the store's clock, as when it
  stood still or stepped back, and the wrong rows stayed until the new actor changed. Schema migration 18 gives each
  life of an actor a number to tell them apart; it is additive, but a 0.40.2 node cannot open the migrated database. See
  [upgrading](docs/how-to/upgrading.md#upgrade-to-0410).
- `cicada` — On PostgreSQL one broken new connection, reset or with a garbled answer, no longer fails the call that
  needed it. The call tries again up to 3 times, within the 10 seconds it waits for a connection. A wrong password or a
  missing database still fails at once.
- `cicada-containers` — A container that printed millions of lines no longer delays its own end for hours.
- `cicada-containers` — `FolderOutputStore` reads only the last record of a log to append to it. It used to read and
  parse the whole stored log for each append, which could take the memory of the node.

## 0.40.2 — 2026-12-14

Nodes and workers finish shutting down even when the caller times out. Transcript readers stop after six
consecutive failures. A stalled store call after a handler returns can no longer keep the turn renewing indefinitely.

### Fixed

- Once an `ActorSystem` or `Worker` reaches `Stopping`, dropping the `stop()` or `stop_with_grace()` future leaves
  cleanup running on Tokio. Later calls wait for the same cleanup with the original grace period. Previously a node
  could keep its heartbeat and projection runners alive, and a worker could leave later callers waiting forever.
  The worker also drains manual batches when polling never started. Keep the runtime and store or source available
  until shutdown finishes.
- `cicada-agents` — `AgentRuns::transcript` could retry indefinitely when the stored log was unavailable after a run
  ended without `/out/transcript.jsonl`, or when a follow could not open. A stored or followed line resets the count,
  as does a successful poll of the stored log alone, even an empty one. The final error frees the follow slot at once.
  Over HTTP the reader sends one `failed` event and closes without `end`.
- `cicada-client` — `ActorClient::node` returns `ClientError::Invalid` for `.` and `..` before sending a request.
  URL parsing used to direct these lookups to the wrong path. This also affects `get node`, `describe node` and
  node details in the TUI. Node listings and turn filters are unchanged.
- `cicada` — Nodes and workers now spend at most one lease TTL waiting for all buffered creates to pass their
  registry checks, including retries. With a live lease, exhaustion fails the turn without effects or handler retry.
  A local commit has a separate TTL including retries and the failure commit after rejection. An unanswered write
  may have applied. The node stops renewing and wakes dispatch without releasing the lease or reporting an outcome.
- PostgreSQL discards pooled connections interrupted in a transaction, preventing the next borrower from committing
  a partial write. SQLite settles interrupted writes from `BEGIN IMMEDIATE` onward so an idle handle frees the
  file lock for other writers while Tokio is running.

### Internal

- `cicada` — Nodes and workers skip two copies of the actor state and message payload per ordinary turn.
  The lease keeper and overtime warning now take only the fields they use from the claim.
- `cicada-sandbox` — The MCP capacity test now waits for both the eight calls at the fake server and
  the ninth call in the queue, so slow HTTP delivery no longer causes a false failure.

## 0.40.1 — 2026-12-13

The agent images' git reads a mirror made with `--ref-format=reftable`, so such a run checks out.

### Fixed

- Agent image: the `command` target of `images/agent/Dockerfile` builds on `debian:trixie-slim` and `claude-code` on
  `node:24-trixie-slim`, both on Debian bookworm before. The runner checks a run's commit out of the mounted mirror with
  the image's own git, and the changes step clones it with that git too; bookworm's git 2.39 cannot read a mirror made
  with `--ref-format=reftable`, which git reads from 2.45 on, so no run of such a mirror could check out. Trixie's git
  is 2.47. Claude Code stays at 2.1.346, and the `sandbox` and `door` targets do not change. An image built `FROM` the
  `command` or `claude-code` target gets trixie's packages; the bases stay tags, so a build takes the packages of its
  day, with no fixed versions. Covered by the step `a_run_checks_out_of_a_reftable_mirror_on_both_images` of
  `AgentRunDockerTest`: a bare reftable mirror, with two branches whose names differ only in case, checks out with
  changes on both images. That step needs the host's git 2.45 or later.

## 0.40.0 — 2026-12-13

A model's prices in the catalog's LLM section can step up past a prompt size: `above = { tokens, input, output,
cacheWrite5m, cacheWrite1h, cacheRead }`. The door counts each answer by its own prompt, its input, cache-write and
cache-read tokens together: above `tokens`, all its tokens at the step's prices, else at the model's own; a server
tool's request price and the context window stay the model's own. Claude Haiku 5.5 costs $0.10 input and $0.50 output up
to 100,000 tokens of prompt and five times that past it (Anthropic's price page, 2026-12-13), so the old rule, to give
each model its highest tier, counted a Haiku run at five times its bill, and a budget stopped it at a fifth of what it
allowed. A cut answer that saw no input still counts the model's context window as 1-hour cache writes, and so at the
step's prices when the window is above the step, the worst case. The door refuses at start a step whose `tokens` is 0 or
not below `contextTokens`, whose price of a kind is lower than the model's own, or whose price has more than 6 decimal
places, and the catalog and `ResolvedLlm::check` refuse it by the same check. The rustdoc example of `LlmConfig` and the
E2E now price Claude Opus 5.5 at its own prices ($4 input, $20 output, $5 and $8 cache writes, $0.20 cache read), not
Claude Opus 5's, so that a cut on it counts about $10.56, not $13.

**BREAKING** for hosts' agent contract snapshots: a resolved run's prices can hold `above`, which a node of 0.39 refuses
as its `ModelPrices` refuses a field it does not know, so the agent run, container and door types' version rises
(`AGENTS_VERSION` 6). Record the agent contract snapshots again (`CICADA_UPDATE_CONTRACTS=true`). In a rolling upgrade
the nodes of 0.40.0 take the three types over once one of them has registered, and the older nodes stop claiming them.
A section without a step, and a run saved before, reads and runs as before, and its `door.json` names no `above`. A
catalog with a step needs this release's door image: an older door refuses a `door.json` with `above`, so the run ends
`failed` with the reason `door` after the runner's wait for the door; move `llm.image` to this release's door image
before giving a model a step. In `cicada-sandbox`, the door's `Price` has the field `above`: a struct literal needs
`above: None`. `ModelPrices` gains `above` too, but it is `#[non_exhaustive]`, so no host code breaks.

A Claude Code run's `usage` event and the usage of its end now count the tokens of the whole run, as its cost already
did: the sum over the result's `modelUsage`, which holds the side requests too, such as WebSearch's. Until now they
took the result's `usage`, which covers the main loop only: a run with a WebSearch counted 443 output tokens where the
door counted 796, at the same cost. A run with side requests now counts more tokens; one without counts the same.

### Added

- `cicada-sandbox`: `Price::above`, an optional `Step` (`tokens` and the five token prices), written in `door.json`
  only when set. The door counts an answer whose prompt is above `tokens` wholly at the step's prices: its cost so far,
  its end and a cut answer agree, each judged by the tokens the door counts, so an answer with `iterations` by their
  sum, which can only count high. The log line's `nanoUsd` and `usage.json` hold that cost. `DoorFile::check` refuses
  a step whose `tokens` is 0 or not below `contextTokens`, a price lower than the model's own, or one of more than 6
  decimal places, and the door exits 2 on it. Covered by
  `an_answer_is_counted_at_the_step_only_when_its_prompt_is_above_it` (`door/usage.rs`),
  `an_answer_is_counted_at_the_step_only_past_its_size_and_logged_so`, `a_cut_answer_is_counted_by_its_own_prompt`,
  `a_price_reads_and_writes_its_step_only_when_it_has_one`, `a_bad_config_exits_2_before_it_listens` and
  `an_answer_under_way_past_the_step_counts_its_input_at_the_step_for_the_budget` (`tests/door.rs`).
- `cicada-agents`: `PriceStep` (`#[non_exhaustive]`, with `PriceStep::new`), set by `ModelPrices::above`; the catalog's
  `above` of a model, in USD of at most 6 decimal places and whole micro-dollars in Rust, reaches the resolved run and
  the door's file. Covered by `a_models_step_reaches_the_run`, `a_step_the_door_refuses_fails_the_catalog` and
  `a_hosts_step_through_resolved_llm_new_has_the_same_rule` (`tests/llm.rs`), and
  `a_claude_code_run_starts_its_door_before_its_agent` (`tests/run.rs`).

### Changed

- **BREAKING** `cicada-agents`: `AGENTS_VERSION` is 6, so the versions of a host's agent run, container and door types
  rise by one; record their contract snapshots again. The raise covers `ModelPrices::above`. Covered by
  `the_run_and_its_container_have_their_contracts`.
- **BREAKING** `cicada-sandbox`: the door's `Price` has the field `above`; a struct literal needs it. `Price` stays
  `Copy`.
- `cicada-agents`: `LlmConfig`'s rule is now to give each model its prices and a step where its price rises past a
  prompt size, and its highest tier only without one. Its example prices Claude Opus 5.5 at its own prices and Claude
  Haiku 5.5 with its step; the E2E's LLM section (`AgentRunDockerTest`) does the same, so the suite's door reads a step.
- `cicada-sandbox`: `ClaudeCodeParser` takes a run's token counts from the sum over the result's `modelUsage`, each
kind over its models, when it has a model, and from the result's `usage` when it is absent, `null`, `{}` or not an
object; the cost stays `total_cost_usd`. The `usage` event and `HarnessEnd::usage`, so `end.json` and the run's
`RunEnd`, keep their fields. Covered by `the_counts_of_one_model_cover_the_side_requests`,
`the_counts_of_two_models_are_summed` and `without_model_usage_the_counts_are_the_main_loop` (`claude_code.rs`), and the
recorded streams in `tests/claude_code.rs`.
- `cicada-agents`: a host policy's MCP servers and app tools no longer reach a `command` run's door at `/mcp`: the run
  drops `Resolved::tools` and `Resolved::app` of a `command` spec, unchecked, before its check is saved, keeping the
  policy's marks, so its `secret` step reads no tool's secret. The catalog never gave them; a run saved before keeps its
  saved check. Covered by `a_command_runs_door_gets_no_tools`.
- `cicada-agents`: a bad server or app section in a host policy's answer to a `command` spec no longer refuses the run
  with `tool.invalid`; the check passes without them. A `claudeCode` run still refuses it. Covered by
  `a_host_policys_bad_server_is_refused_with_the_cause` and `a_host_policys_bad_app_section_is_refused_with_the_cause`.
- `cicada-sandbox`: the `door` subcommand's help names a door without the LLM part, which reads no key file; a test
  shows such a door answers `GET /ready` (`a_door_without_the_llm_is_ready`).

## 0.39.0 — 2026-12-13

A `command` run can use an egress profile: it gets a door without the LLM, which serves only its `CONNECT` proxy for
the profile's hosts, so a setup run such as `npm ci`, or a scanner that asks `api.osv.dev`, reaches the hosts it needs
and no other. Until now only a Claude Code run had a door, and the spec's own check refused a `command` spec with a
profile (`egress.harness`). The door takes its image, egress network and limits from the policy's LLM section; it
reads no key and has no budget. The runner already gave every harness's program the proxy variables at the door.

A `claudeCode` spec can name Claude Code's `effort` (`low`, `medium`, `high`, `xhigh` or `max`), which the runner
passes as `--effort`; without it, Claude Code's own default, `medium` on Claude Opus 5.5. The door now checks a
request's top-level `output_config` as it checks a `system` message's: only a string `effort`.

The catalog's LLM section can say that its secret is a Claude subscription's OAuth token (`keyKind = "oauthToken"`,
ADR 0107), such as `claude setup-token` gives: the door sends it upstream as `Authorization: Bearer` with the beta
`oauth-2025-04-20`, and it never enters the agent's container. It is opt-in, for a developer's own runs on their own
machine, not for a node that runs other people's specs; the budget counts at the API's prices, a cap on use there and
not a bill. It is checked by tests before a fake upstream, not yet by a run against the API.

**BREAKING** for hosts' agent contract snapshots: a `command` run's saved setup can now ask for a door without the LLM
part, which a node of 0.38 would not replay, so the agent run, container and door types' version rises (`AGENTS_VERSION`
5). Record the agent contract snapshots again (`CICADA_UPDATE_CONTRACTS=true`). In a rolling upgrade the nodes of 0.39.0
take the three types over once one of them has registered, and the older nodes stop claiming them. The rule
`egress.harness` is gone: a `command` spec with a profile now gets a door, or, when the policy answered it without an
LLM section, the new rule `egress.door`; a host's own policy answers such a spec with a section, as it does a
`claudeCode` spec's. A catalog that still names a door image older than 0.39.0 makes such a run end `failed` with the
reason `door`, and only after the runner's 5-minute wait for the door, as the old door refuses a `door.json` without the
LLM part: move `llm.image` to this release's door image before a host gives a `command` spec a profile. In
`cicada-sandbox`, `DoorFile`'s `upstream`, `keyFile`, `budget` and `prices` are `Option`s, and `DoorFile::key_path`
answers an `Option`. The spec's `effort` is under the same raise. Both `HarnessSpec::ClaudeCode` variants, the spec's in
`cicada-agents` and the run file's in `cicada-sandbox`, have the field `effort`: a struct literal or a pattern without
`..` no longer compiles. A spec with `effort` needs this release's agent image, as an older runner refuses a run file
that names it (`badInput`); a spec without it runs on an older image as before. The door refuses a top-level
`output_config` that is not an object or holds another key than a string `effort`, which it forwarded before; the pinned
Claude Code sends only `effort` there. The LLM section's `keyKind` is under the same raise, in `ResolvedLlm` and so in
the door's and the container's state: a section without it, and a run saved before, reads as `apiKey`. An `oauthToken`
run needs this release's door image: an older door refuses a `door.json` with `keyKind`, so the run ends `failed` with
the reason `door` after the runner's wait for the door. A section of an API key writes no `keyKind`, and runs on an
older door image as before.

### Added

- `cicada-agents`: a `command` run with an egress profile has a door without the LLM part. The catalog answers its LLM
  section for such a spec, resolved as for a `claudeCode` spec that names no model or budget, and the run keeps it and
  checks it as a Claude Code run's (`llm.invalid`); only its image, egress network and door limits are used. The
  door's request says so in the new `DoorRequest::without_llm` (`withoutLlm`), false when absent, as in a request an
  older node saved: its `door.json` holds the token, the profile's hosts and nothing of the LLM, the `secret` step reads
  no key secret and saves only the run token, and the door's container gets no `/in/key`. The agent's run file names
  the door and the token as a Claude Code run's does, and the runner gives the program the proxy variables at the door
  and none of the LLM's. Its end has `egress` (the tunnels and the refused names), `doorOutputs`, and an `llm` with no
  request and cost 0, which keeps the proxy's refusals by rule; it cannot end `budgetExceeded`. A host without an API
  key may write an LLM section whose key secret it never fills: its `command` runs read no key. MCP tools stay with
  `claudeCode` runs (`tool.harness`). Covered by `a_command_run_with_a_profile_gets_a_door_without_the_llm`,
  `a_door_request_without_the_field_has_the_llm_part`, `a_command_spec_with_a_profile_keeps_and_checks_its_section`
  (`tests/run.rs`) and `a_command_spec_with_a_profile_gets_the_section_for_its_door` (`tests/llm.rs`); on Docker,
  `AgentRunDockerTest`'s `a_command_runs_egress_goes_through_its_door`, a `command` run whose `curl` reaches a listed
  host through the door and is refused an unlisted one.
- `cicada-agents`: the run's rule `egress.door`, after `egress.invalid`: a `command` spec with an egress profile that
  the policy answered without an LLM section, whose door would have no image, network or limits. A profile resolved
  for a `command` spec that lists the LLM upstream's host is still refused with `egress.invalid`, though its door has
  no upstream. Covered by `a_command_spec_with_a_profile_and_no_section_is_refused`.
- `cicada-sandbox`: a door's file without the LLM part. `upstream`, `keyFile`, `budget` and `prices` come all together
  or not at all, a partial set refusing to start and naming the missing fields, and `serverTools` and `betas` only with
  them; `format` stays 1, so a door of this version still reads an older node's file. Without the LLM part the door
  serves `/ready`, its proxy and its MCP endpoint, answers the LLM endpoints with 404 as any other path, reads no key
  file, and writes a usage with no request and cost 0. New: `DoorFile::without_llm`, `DoorFile::has_llm` and
  `DoorFile::has_model`. Covered by `a_door_without_the_llm_tunnels_and_answers_the_llm_endpoints_404`
  (`tests/egress.rs`) and `a_bad_config_exits_2_before_it_listens` (`tests/door.rs`).
- `cicada-agents`: a `claudeCode` spec's optional `effort`, `Effort` with the levels `low`, `medium`, `high`, `xhigh`
  and `max` (lowercase in JSON); another level fails to parse, naming them. The run writes it into the run file's
  harness, only when set. Covered by `a_claude_code_spec_takes_each_effort_level_and_refuses_another_naming_them`
  (`tests/spec.rs`) and `the_run_file_names_the_specs_effort_and_none_without_it` (`tests/run.rs`).
- `cicada-sandbox`: the run file's Claude Code harness takes `effort`, `Effort` with the same levels, and the runner
  starts Claude Code with `--effort <level>` after `--max-turns`; without it, no `--effort`. New: `Effort`,
  `ClaudeCode::effort` and its field. Covered by `claude_code_gets_the_effort_of_the_run_file`,
  `a_run_file_with_another_effort_is_bad_input` (`tests/runner.rs`) and `the_arguments_are_the_harness_own`.
- `cicada-agents`: the LLM section's optional `keyKind`, `KeyKind` with `apiKey` (the default) and `oauthToken`
  (camelCase in JSON and TOML); another value fails the catalog, naming both. `LlmConfig::key_kind` and
  `ResolvedLlm::key_kind` carry it, written only when it is `oauthToken`; the run's door gets it in `door.json` only for
  `oauthToken`, and a `command` run's door, which has no LLM part, never. The secret is read from `keySecret` as for a
  key. Covered by `the_kind_of_key_reaches_the_run`, `another_kind_of_key_fails_the_catalog_naming_the_kinds`
  (`tests/llm.rs`) and `the_door_gets_the_kind_of_key` (`tests/run.rs`).
- `cicada-sandbox`: the door's file takes `keyKind`, `door::KeyKind`, only with the LLM part (a file without it that
  names `keyKind` is refused at start, naming it); `DoorFile::key_kind` writes it only for `oauthToken`, so an older
  door still reads every file of an API key. With `oauthToken` the door sends the key file's secret as
  `Authorization: Bearer` and no `x-api-key`, and adds `oauth-2025-04-20` (`door::OAUTH_BETA`) to the request's betas,
  once, also when the request named it, which it lets through though `betas` does not list it; with an API key that
  beta stays refused unless listed. The agent still sends only the run token, and the door's checks, places, budget
  and counts are unchanged. New: `KeyKind`, `OAUTH_BETA`, `DoorFile::key_kind` (field and setter) and
  `DoorFile::kind_of_key`. Covered by `a_subscriptions_token_is_swapped_in_with_its_beta`,
  `a_subscriptions_door_takes_only_the_run_token_and_a_keys_door_not_its_beta` and
  `a_bad_config_exits_2_before_it_listens` (`tests/door.rs`). Not yet checked against the API: no token was given for
  the change's recording.

### Changed

- **BREAKING** `cicada-agents`: `AGENTS_VERSION` is 5, so the versions of a host's agent run, container and door types
  rise by one; record their contract snapshots again. The raise covers `DoorRequest::without_llm` and a `command` run's
  door, the spec's `effort`, and `ResolvedLlm::key_kind`. Covered by `the_run_and_its_container_have_their_contracts`.
- **BREAKING** `cicada-agents`: the spec's own check no longer has the rule `egress.harness`; a `command` spec with a
  profile passes it, and the run gives it a door or refuses it with `egress.door`. The message of `tool.harness` now
  says that only a `claudeCode` run's door serves tools. Covered by `a_command_spec_with_a_profile_passes_its_own_check`
  (`tests/spec.rs`).
- **BREAKING** `cicada-sandbox`: `DoorFile`'s `upstream`, `key_file`, `budget` and `prices` are `Option`s, none in a
  door without the LLM part, and `DoorFile::key_path` answers `Option<PathBuf>`. `DoorFile::new` still makes a file
  with the LLM part, and `DoorFile::price` adds the prices to one without. The runner's scenario of a `command` run
  with a door now says that the program gets the proxy variables at the door, and not the LLM's
  (`a_command_run_with_a_door_waits_and_gets_none_of_it`).
- **BREAKING** `cicada-agents` and `cicada-sandbox`: both `HarnessSpec::ClaudeCode` variants have the field `effort`;
  a struct literal or a pattern without `..` needs it.
- **BREAKING** `cicada-sandbox`: the door checks a request's top-level `output_config`: an object holding only a string
  `effort`, or empty. Another key, such as `format` or `task_budget`, an `effort` that is not a string, or a value that
  is not an object is refused with 403 under the rule `field`, naming `output_config`; before, it was forwarded
  unchecked. A replay of the 122 request bodies of the pinned Claude Code's first recording passed. Covered by
  `a_requests_effort_or_empty_output_config_passes` and `another_top_level_output_config_is_refused_naming_it`
  (`tests/door.rs`).

## 0.38.1 — 2026-12-13

The door lets Claude Code's `system` messages through again: Claude Code 2.1.346 adds `output_config` with an
`effort` to them on every request, which the door refused, so every real Claude Code run failed at its first request.

### Fixed

- `cicada-sandbox`: since 0.37.0 every Claude Code run through the door failed at its first request. Claude Code
  2.1.346 sends `role: "system"` messages holding `output_config` (`{"effort": "medium"}`, the mid-conversation effort
  change), and the door allowed only `role` and `content` on a message, so it answered 403 and Claude Code reported
  `authentication_failed`. A `system` message may now hold `output_config` whose only key is `effort`, a string, or
  that is empty (`{}`); the level is not checked against a list, as the API checks it. Effort changes how many tokens
  a turn uses, which the door counts and `max_tokens` caps, not what a token costs. Any other `output_config` on a
  message stays refused with the rule `message`, its 403 naming `output_config`: on a `user` or `assistant` message,
  one that is not an object, one with another key (such as `format` or `task_budget`), or an `effort` that is not a
  string. All 122 message requests of a recorded set of Claude Code runs now pass the door's check, against 9 before.
  Covered by `a_request_as_claude_code_sends_it_passes_whole`,
  `a_system_messages_effort_or_empty_output_config_passes` and
  `another_output_config_on_a_message_is_refused_naming_it` (`tests/door.rs`). The door image's tag moves with the
  release: point the catalog's `llm.image` at the new one.

## 0.38.0 — 2026-12-13

An agent run that does not start no longer leaves its record, `/cicada/run.json`, in the output store for good. A run
that ends `notStarted` after its check wrote the record and before it asked for its container (a door's secret is
missing, a pool does not grant) removes it as the last step of that path, and so does the cleanup of a run cancelled,
or failed for good, before it asked for its container. When the store fails the remove, the end names the key in
`outputs` and the node logs the store's error. The `notStarted` ends whose key still holds something, a container that
was not made and a store that could not answer the check, name the key in `outputs` too. A run's end also names its
door's outputs, `doorOutputs`, so a host that deletes a run's outputs by its end finds the door's as well.

**BREAKING** for hosts' agent contract snapshots: the run's journal can hold the new step `forget`, which a node of
0.37 cannot replay, so the agent run, container and door types' version rises (`AGENTS_VERSION` 4). Record the agent
contract snapshots again (`CICADA_UPDATE_CONTRACTS=true`). In a rolling upgrade the nodes of 0.38.0 take the three types
over once one of them has registered, and the older nodes stop claiming them; a run in flight on 0.37 goes on under the
new code, and there is no way back to 0.37 for a run that saved `forget`. A `notStarted` end may now have `outputs`:
code that took it as a sign of a started container checks the outcome. A later run that names a not-started run's
outputs as a stored input is refused with `input.outputs` (no record) instead of `input.missing`. `RunEnd` gains
`doorOutputs` under the same raise. Runs that ended before 0.38.0 do not name their door's outputs: they sit at
`<prefix>door-<id>`, beside the agent's `<prefix><id>`.

### Added

- `cicada-agents`: `RunEnd::door_outputs` (`doorOutputs`), the output store's key of the run's door's `/out`, its
  `usage.json` and what the door's container actor keeps of it. A host that deleted a run's outputs by `outputs`,
  without the containers' `output_retention`, never found the door's and kept them for good. The run sets the field
  from its saved `setup` on every end after it asked for its door (`completed`, `failed`, `noEnd`, timed out, stopped,
  invalid output, and `notStarted` with the reason `container`), so a replay names the same key; a run without a door,
  or that ended before it asked for it, names none, and a run without an end (cancelled, or failed for good) names
  neither key. After `noEnd`, or a door whose end did not come within 2 minutes of its stop, the door may still write
  there. Part of the `AGENTS_VERSION` 4 raise: the agent run type's contract changes, so record its snapshot again.
  Covered by
  `a_completed_command_run_answers_its_result_and_removes_its_container`, `the_ends_llm_is_what_the_door_counted`,
  `a_run_without_its_agents_end_stops_and_removes_its_door`, `a_run_refused_by_its_pool_names_no_doors_outputs`,
  `a_run_whose_container_was_not_made_names_its_doors_outputs` and `the_run_and_its_container_have_their_contracts`;
  on Docker, `AgentRunDockerTest` reads the door's `usage.json` from the key the end names.

### Changed

- **BREAKING** `cicada-agents`: `AGENTS_VERSION` is 4, so the versions of a host's agent run, container and door types
  rise by one; record their contract snapshots again. The raise covers the run's step `forget` and `RunEnd`'s new
  `doorOutputs`. Covered by `the_run_and_its_container_have_their_contracts`.

### Fixed

- `cicada-agents`: a run that ended `notStarted` (`door` or `pool`) after its check wrote its record left the record
  in the output store for good, as no container existed to remove it and the end named no key. The run now removes the
  key as the last step of that path, `forget`, after the `secret` step, the permit's `take`, or the place's (after the
  permit's release); its result is saved, so a replay does not call the store again. A remove that fails is logged at
  `warn` with the run's address and the key, and the end names the key in `RunEnd::outputs`; the run keeps its own
  reason. Covered by `a_refused_pool_answers_not_started_and_creates_nothing`,
  `a_placement_pool_that_does_not_grant_gives_the_permit_back_and_removes_the_record`,
  `a_missing_secret_ends_the_run_before_its_pools` and `a_store_that_cannot_remove_the_record_has_the_end_name_it`.
- `cicada-agents`: the cleanup of a run whose main journal has its setup and no request for its agent container (a
  run cancelled while it waits for a pool, or between its door and its container, and one whose main code failed for
  good before it) now removes the record as its last step, after the give-backs; a failed remove is logged and the
  cleanup still ends well. A run that asked for its container leaves the record with the container's outputs. Covered
  by `a_run_cancelled_while_it_waits_for_its_permit_removes_its_record`,
  `a_cancel_whose_store_cannot_remove_the_record_still_ends_cancelled`,
  `a_run_failed_for_good_before_its_container_removes_its_record`,
  `a_cancel_before_the_agent_stops_and_removes_the_door` and
  `a_cancelled_run_stops_its_container_and_gives_the_pools_back_after_its_end`; a 0.37.0 journal waiting for its
  permit, and a 0.37.0 cleanup parked at `permit:wait` or `doorEnd`, replay through to `forget`
  (`a_main_journal_of_0_37_waiting_for_its_permit_replays_to_forget`,
  `a_cleanup_journal_of_0_37_parked_at_a_wait_replays_to_forget`).
- `cicada-agents`: the `notStarted` end of a run whose container was not made (`container`) and the one of a store that
  could not answer the check (`outputsUnavailable`) named no key, though the first holds the record, and maybe log
  lines the archiver kept, and the second may hold it, as a write that answered an error may have landed. Both now name it in `outputs`; the first is decided inside the saved `read` step, so a
  0.37.0 journal replays its saved end unchanged, and it removes nothing, as the container actor's removal lets its
  output retention delete the key. One leak stays, named in `AgentRun`'s rustdoc: a `check` step run again after a
  crash, whose earlier attempt wrote the record, that now answers `refused` or `policyUnavailable`. Covered by
  `a_bind_mount_whose_source_is_not_absolute_does_not_start`,
  `a_container_the_runtime_does_not_create_names_its_outputs`,
  `a_store_that_cannot_answer_ends_the_run_not_started` and `the_containers_end_decides_first`.

## 0.37.1 — 2026-12-13

A host of flows can list their runs without code of its own: the ready-made projection `cicada.flow-runs` holds one
row per run of the flow types the host names, with its status, failure, start, end and open wait, so a run that failed
for good, which tells no watcher and leaves no dead letter, is one read away. A call of an `ActorTools` tool whose
request is dropped no longer leaves its inbox without an end, and a call that could not read its inbox says so instead
of saying that no answer came. The `failed` event of a run's transcript over HTTP names only the kind of failure, never
a store's own error text, and the node logs the error.

### Added

- `cicada-actors`: `FlowRuns`, the projection `cicada.flow-runs` (ADR 0102), declared with `App::project` or
  `ActorSystemBuilder::project` and built with `FlowRuns::of::<ReviewFlow>().flow::<RunFlow>()`, each source named
  by the flow's `Flow::TYPE`: the first flow is given at construction, so a list without one cannot be built, and a
  flow added twice counts once. One row per run, key `run`, ordered by the run's
  creation time in milliseconds, so a descending read is newest first. The row, `FlowRunRow` with `FlowRunStatus`,
  holds `type`, `status` (`running`, `cancelling`, `done`, `cancelled`, `failed`), `failure` (at most 1000 characters),
  `startedAt`, `endedAt` (`FlowState::ended_at`, null for a run that ended before 0.37.0), `waiting` (the id of
  `FlowState::open_wait`, null in a sleep), `parent` and `labels`; a read filters on `type` and `status`, as in
  `cicada get rows cicada.flow-runs --filter status=failed`. Its `VERSION` is Cicada's, 1; the row's schema is pinned
  with it in `crates/cicada-actors/tests/contracts/cicada.flow-runs.json`, so a changed row without a raise fails a
  test. A node with a second `FlowRuns` refuses to start. A state that is not a flow run's is
  that actor's error. A flow type no longer added keeps its rows until the projection is removed with
  `cicada delete projection cicada.flow-runs`. Covered by `crates/cicada-actors/tests/flow_runs.rs` and
  `the_row_of_the_flow_runs_matches_its_snapshot_at_its_version` in `crates/cicada-actors/tests/wire_formats.rs`.
- `cicada-examples`: example 23, `examples/src/flow_runs.rs`: a build flow whose run that does not compile fails for
  good and is read from `cicada.flow-runs`, newest first with its failure and end (`examples/tests/flow_runs.rs`).

### Fixed

- `cicada-agents`: `ActorTools` created a call's inbox and then sent it `expire`; a request dropped between the two
  (the door's connection closes) left the inbox for good. The two now run on a task of their own that the call waits
  for, so a dropped request still gives the inbox its expiry, and sends the target nothing more. A node that stops or
  crashes between the two still leaves the inbox, as the rustdoc of `ActorTools` says. A setup task that panics
  answers `the tool <tool> could not create its inbox; see the node's log`. Covered by
  `a_call_dropped_after_one_poll_leaves_no_inbox_after_its_expiry`.
- `cicada-agents`: an `ActorTools` call whose reads of its inbox failed, or found a state it could not decode,
  answered `no answer came within N seconds` at its limit, as if the target had not answered. When the last read
  before the limit failed, the tool error is now `the tool <tool> could not read its call's inbox; see the node's
  log`, where the first failed read is logged; a target that did not answer keeps the old text. Covered by
  `an_inbox_that_cannot_be_read_says_so_at_the_limit`.
- `cicada-agents`: the `failed` event of the transcript route (`AgentRuns::transcript_router`) carried the
  `TranscriptError`'s own text, which can name an output store's bucket, a database's error or a Docker message, and
  nothing logged it. Its `message` now names only the kind of failure, such as `the output store failed; see the
  node's log`, and the route logs the error with the run type and the run's address: at `warn` when the actors' store
  is unavailable, at `error` otherwise. The event's shape stays `{"message": …}`; `AgentRuns::transcript` still gives
  the full error. Covered by `the_route_ends_with_failed_on_a_reader_error` and
  `the_route_answers_a_failed_lookup_with_one_failed_event`.

## 0.37.0 — 2026-12-13

Each agent run gets a network of its own, `internal` and `isolated`, which its container joins as `agent` instead of
having none: the first piece of the run's door (ADR 0097), which will be the agent's only route out. The network holds
the agent and, for a Claude Code run, its door, the agent's only route to the LLM, so it reaches no other host outside
its run. A container job can now own networks: the container actor ensures them
before it creates the container and removes them after it, the last container of a shared network removing it, through
the new required `ContainerRuntime::remove_network`.

The agent image also gains the door's own target, and `cicada-sandbox door --listen` takes a host name, so the door
listens on the run's network only. The agents' catalog gains an LLM section, what each Claude Code run's door needs (its
image, the upstream, the models' prices, the betas and the budget), checked by the door's own rules when the catalog
loads and carried to the run; the real key comes from a new `SecretStore`, such as `FolderSecrets` for Docker's and
Kubernetes' secret folders. Each Claude Code run now starts its door in a container of its own before its agent, on the
run's network as `door` and on the catalog's egress network, with its config and the real key as secret files, and
stops and removes it after the agent. The runner in the agent's container waits for the door's `GET /ready`, at most 5
minutes, and starts Claude Code with the door as its `ANTHROPIC_BASE_URL` and the run token as its `ANTHROPIC_API_KEY`,
so the agent never holds the real key. A Claude Code spec may ask a budget of its own, up to the catalog's new budget
`max`; the run reads what its door counted into its end (`llm`), and ends `budgetExceeded` when the door refused for
the budget and the agent then failed or gave no valid result. The door also serves an HTTP `CONNECT` proxy behind the
run token for the hosts its config's new `egress` lists, by name and port and without breaking TLS, connecting only to
the global addresses it resolved itself (private ones where an entry allows them) and refusing plain HTTP. The agents'
catalog gains egress profiles, named lists of such hosts that a spec picks with its
new `egress`, and the trifecta rule: a run whose mounts and profile together bring private data, untrusted content and
a way out is refused (`trifecta`), for every author and harness; a mount counts as private and a profile as untrusted
and a way out unless the catalog marks them otherwise. A Claude Code run now uses its profile: the node gives the
door the profile's hosts, the runner points the agent's programs at the door's proxy with `HTTPS_PROXY`, `HTTP_PROXY`
and their lowercase names, keeping loopback and the door itself in `NO_PROXY`, and turns off WebFetch's preflight, and
the run's end counts the tunnels and the refused names (`egress`); a `command` spec with a profile is refused
(`egress.harness`), as only a Claude Code run has a door. The catalog's LLM section names the API's server tools a
Claude Code spec may ask for with its new `serverTools`, such as `web_search`, each untrusted and a way out unless the
catalog marks it otherwise; the door lets through those the run asked, and the trifecta rule, now the catalog's last,
counts them. The catalog also names MCP servers, each with its URL, the secret that holds its credential and the
tools a run may use, every tool with the marks the host must give it; a Claude Code spec asks for tools as
`<server>/<tool>` with its new `tools`, and the trifecta rule counts each one's marks. An app can offer its agents
tools of its own: a host implements the new `ToolProvider` and merges `AgentRuns::tools_router`, which serves them as
MCP over HTTP to each run's door, behind a secret of the host's. The ready-made `ActorTools` is such a provider whose
tools are actors: each call is a message to the actor the host names, and its reply, within the tool's time limit, is
the answer.
The door also serves MCP at `/mcp` behind the run token for the remote MCP servers its config's new `mcp` lists: it
lists only the run's tools of each, as `<server>__<tool>` with the server's own definition, and sends each call to its
server with the server's credential, which the agent never sees. A Claude Code run now uses its tools: the node reads
each server's secret before the pools, gives the door the run's servers and tools with each credential as a secret
file, the runner adds the door's `/mcp` to Claude Code's MCP config as the server `door`, and the run's end counts each
tool's calls and errors (`mcp`). The catalog's new `app` section names the app's own tools with their marks, the URL
of the node's tool route, plain HTTP allowed, and the route's secret; a spec asks for them as `app/<tool>`, and the run
gives its door the server `app` at the run's own route of `tools_router`. A spec can name stored inputs with its new
`storedInputs`, files of an earlier agent run's `/out` that the node copies into `/in` before the program starts
(ADR 0104), up to the catalog's new `inputBytes`: each run records itself under its outputs key as
`/cicada/run.json`, and a stored input brings the `private` and `untrusted` marks of the run that made it to the
trifecta rule. A start of a long-running Docker container with secret files no longer hangs until the container
stops, as it could since 0.28.1.

**BREAKING** for a host's own `ContainerRuntime`, such as a test runtime: it implements `remove_network`. Agent runs
need Docker 28 or later, where the container runtime alone needs 25: on an older Docker a run ends `notStarted` with
Docker's message. Each running run holds one bridge network, so Docker's default address pools, about 30 networks, bound
the runs one daemon runs at once unless the operator widens them. The agent run and container types' version rises
(`AGENTS_VERSION` 3), so in a rolling upgrade the new nodes take them over; record their contract snapshots again
(`CICADA_UPDATE_CONTRACTS=true`). A Claude Code run is refused without an LLM section (`llm.missing`): give the catalog
its `llm`, or have a host's own policy set `Resolved.llm` with `ResolvedLlm::new`. A host of Claude Code runs hosts
`runs.door()` beside `runs.containers()`, and gives every node that hosts either the run or the door type its secret
store with `AgentRuns::with_secrets`: without the store or the secret a Claude Code run ends `notStarted` (`door`), and
without the door type each such run waits 2 minutes for a door that never ends. Rebuild the agent images at 0.37.0: the
runner of an older image does not know the run file's `door` and ends every Claude Code run that has one `badInput`.
Rebuild the door and agent images together: a door image older than the door's `/mcp` refuses a `door.json` with `mcp`
and exits 2, so a run with tools fails (`door`), and an agent image older than its MCP server `door` runs without it, so
the run's tools are silently missing; a door image older than the app's tools refuses the server `app` over plain HTTP
and exits 2, so a run with app tools fails (`door`). Each MCP server's secret goes into the secret store of every node
that hosts the runs: without it a run that asks for one of its tools ends `notStarted` (`door`). Host code that builds
`HarnessSpec::ClaudeCode` field by field adds its `budget` and `server_tools`, and `ResolvedLlm::new` takes the spec's
budget as a third argument; a caller that matches on `RunOutcome` meets `BudgetExceeded`.

A flow run records when it ended (ADR 0106): the turn that marks it done, cancelled or failed saves its store time as
`endedAt`, once, and a later turn of the ended run leaves it, so a list of runs can show each run's end from its state
alone. The field changes the contract of every flow, so Cicada's base version of flows (`FLOW_VERSION`) goes from 1 to
2 and every flow type replaces its registration in a rolling upgrade, with no change in the host's code; a 0.36 node
stops claiming flow turns once a 0.37 node has registered, until it is upgraded. A run that ended before, its last turn
on an older node during the upgrade included, has no `endedAt`. 0.37 reads every flow state saved since 0.17.

**BREAKING** for Rust code that builds `FlowState` by all its fields, or matches it exhaustively: add
`ended_at: None`, or `..`. Record the contract snapshots of flows again (`CICADA_UPDATE_CONTRACTS=true`): each shows
base version 2.

### Changed

- **BREAKING** `cicada-actors`: `FlowState` gains `ended_at: Option<Timestamp>`, `endedAt` on the wire as an RFC 3339
  string, written only when set (ADR 0106). The turn that moves a run to `done`, `cancelled` or `failed` sets it to that
  turn's time, the store time of its claim, once; a later `Continue`, a late reply, the turn that sends the outcome to
  the caller and `Remove` leave it. The typed check refuses it on a running or cancelling run; an ended run without it
  is valid, as every run that ended before 0.37.0 has none. `cicada_actors::flow::FLOW_VERSION` is 2, so the contract
  of every flow type changes and replaces a registration of 0.36 or earlier at a node's start, by the version rule of
  ADR 0100; the host raises nothing. Covered by `ended_at_belongs_to_ended_runs_and_round_trips`,
  `every_end_records_its_time_once` in `tests/flow_keep.rs`, `a_flow_has_its_version_and_cicadas_base_version` and the
  contract fixture `tests/contracts/test.sign-up.json` of `cicada-actors`, the snapshots `e2e.flow.json` and
  `flows.onboarding.json` of the sample service and `test.agent-run.json` of `cicada-agents`, and in
  `examples/tests/flow_onboarding.rs` `an_upgraded_binary_replaces_a_registration_at_base_version_1`, with the new
  fixture `examples/tests/fixtures/flows.onboarding-0.35.json`, next to the cases of 0.17 and base version 0.
- `cicada-actors`: the rustdoc of `FlowRun::start`, `start_in` and `start_child_in` is rewrapped at 120 columns,
  `FlowMsg`'s names `Remove`, and `Flow::keep`'s says that a run whose saved route belongs to a flow (`reply.run` set)
  has no removal either.
- **BREAKING** `cicada-containers`: `ContainerRuntime` gains the required `remove_network(name)`, which removes the
  network named exactly `name` and answers `NetworkRemoval::Removed`, `Absent` when there is none, or `InUse`, keeping
  it, while a running container is attached; a created or exited container keeps no network, as on Docker. The Docker
  backend inspects the name and deletes the id it found, so an id or a prefix of one removes nothing; Docker's 403 and
  409 for active endpoints are `InUse`. `FakeRuntime` implements it, with `Method::RemoveNetwork` and
  `Call::RemoveNetwork`. A host's own runtime adds it; no default, as one that removes nothing would leave a network
  behind for each container of a job that has one. Covered by the fake's `remove_network_…` tests and the step
  `remove_network_keeps_one_in_use_and_never_takes_an_id_prefix` of `ContainerDockerTest`.
- `cicada-containers`: Docker's answer to `ensure_network` when its address pools are used up (400 `all predefined
  address pools have been fully subnetted` on Docker 25 and later, checked on Docker 29; 404 `could not find an
  available, non-overlapping IPv4 address pool` before) is `Conflict`, so a container job ends at once instead of
  retrying. Covered by `used_up_address_pools_are_a_conflict`.
- **BREAKING** `cicada-agents`: an agent container joins its run's own network, `<container name>-net`, `internal` and
  `isolated`, with the alias `agent` and the label `cicada.agent-run` (`RUN_LABEL`) set to the run's address, instead
  of having no network; the network is removed with the container, at the run's end and on cancel. `ContainerRequest`
  gains `network: Option<RunNetwork>` (`name`, `run`), written only when set: a container request saved before 0.37.0
  has none and keeps no network, and no network is ensured or removed for it. `AGENTS_VERSION` is 3, so both agent
  types' versions rise. A network left behind is the operator's to prune: `docker network prune --filter
  label=cicada.agent-run`. Covered in `tests/run.rs` by `the_container_is_a_hardened_child_with_the_runs_inputs`,
  `the_runs_network_is_internal_isolated_labelled_and_ensured_before_the_create` and
  `a_request_saved_without_a_network_keeps_none`, and by the step `a_run_has_no_way_out_and_its_network_goes_with_it`
  of `AgentRunDockerTest`, whose TCP connect to a public address fails.
- **BREAKING** `cicada-agents`: a run refuses a `claudeCode` spec whose policy answered no LLM section, with the rule
  `llm.missing`, and one whose section fails `ResolvedLlm::check`, with `llm.invalid` and the cause; it drops a
  `command` spec's section unchecked. It decides this in its saved `check` step, whatever the policy, so a host's own
  policy sets `Resolved.llm` for a `claudeCode` spec with `ResolvedLlm::new`; it could not reach the LLM before either,
  with no network. A run checked before 0.37.0 keeps its saved check: no section, and its run file names the spec's
  model. The run file of a run with a section names the section's `model`. The container's contract changes with
  `Resolved`; its snapshot is recorded again at the same version. Covered in `tests/run.rs` by
  `a_claude_code_spec_without_an_llm_section_is_refused`, `a_host_policys_bad_llm_section_is_refused_with_the_cause`,
  `a_command_spec_gets_no_llm_section`, `a_spec_without_a_model_runs_the_default_model` and
  `a_run_checked_before_the_upgrade_keeps_its_check`.
- **BREAKING** `cicada-agents`: `HarnessSpec::ClaudeCode` gains `budget: Option<u64>`, so host code that builds the
  variant field by field adds it, and `ResolvedLlm::new(config, model, budget)` takes the spec's budget in
  micro-dollars, or `None` for the section's `default`, under the catalog's rule (`llm.budget`). The run's and the
  agent container's contracts change; their snapshots are recorded again at the same version.
- `cicada-agents`: every agent run writes its record `/cicada/run.json` under its outputs key in its `check` step
  (ADR 0104), so a host that lists a run's files sees it, and a run whose output store fails that write ends
  `notStarted` (`outputsUnavailable`) where it ran before. Covered by
  `a_store_that_cannot_answer_ends_the_run_not_started` in `tests/run.rs`.

### Added

- `cicada-sandbox`: `cicada-sandbox door --listen` takes a host name with its port as well as an address. The door
  resolves it once at start and binds every address it gives, so a name with an IPv4 and an IPv6 address answers on
  both; a name that does not resolve, or an address the host does not have, exits 2 with the cause before the door is
  ready. `door::serve_all` serves on several listeners at once; `door::serve` stays, on one. Covered by
  `a_name_binds_every_address_it_gives` and `a_name_it_cannot_use_exits_2` in `crates/cicada-sandbox/tests/door.rs`.
- `images/agent/Dockerfile`: the target `door` (ADR 0097, part 7), Alpine pinned by digest with CA certificates for the
  upstream and the `/bin/sh`, `dd` and `chmod` secret files need, the static `cicada-sandbox`, user 10001 and an `/out`
  it owns; its entry point is `cicada-sandbox door --in /in --out /out --listen door:8080`, so the door answers only on
  the network where the name `door` is its alias. No run starts it yet.
- `cicada-containers`: `ContainerJob::networks(&request) -> Vec<NetworkSpec>`, none by default: the networks the
  container actor owns for a container. It ensures each in its create step, after the spec and inputs are built and
  before the create, again when the step runs again; an `Unsupported`, `InvalidSpec` or `Conflict` ends the container
  `failed` as `notStarted` at once with the runtime's message, and any other error counts and backs off. After `Remove`
  removed the container it removes each: `InUse` and `Absent` are no errors, so the last container of a shared network
  removes it. The container's removal keeps trying as before; once it is gone a network's removal counts its errors
  from 0 and, at `max_errors`, logs a warning naming the network and ends `Removed`. The actor's messages and state do
  not change, so `CONTAINER_VERSION` stays 0; a host that gives networks raises its own `VERSION` with its request.
  Covered by the network tests of `tests/actor.rs` and `a_network_removal_that_keeps_failing_logs_one_warning_naming_it`
  of `tests/warnings.rs`.
- `e2e`: the suite's teardown and the agent class's hooks remove the networks named `cicada-rs-e2e-agent-*` too
  (`remove_agent_leftovers`, `agent_networks`).
- `cicada-agents`: `CatalogConfig.llm`, an `LlmConfig`: the door's `image`, the `upstream`, the `keySecret` (the name
  of the secret with the real key), the `egressNetwork`, the `models` with their `ModelPrices` by full model ID, the
  `defaultModel`, the `betas`, the `budget` (`LlmBudget`, its `default`) and the `doorLimits` (`DoorLimits`, 500
  thousandths of a core and 256 MiB by default, at least 100 and 64 MiB). Amounts are USD numbers of at most 6 decimal
  places, kept as whole micro-dollars. `Catalog::new` checks it by the door's own check of the `door.json` it gives,
  the upstream's URL rule, the image as the agents', the secret-name and Docker network-name rules and the limits'
  floors, so a catalog that loads gives doors that start; the egress network's existence is not checked. The catalog
  answers a `claudeCode` spec with `Resolved.llm`, a `ResolvedLlm` with every model's prices and `model`, the spec's or
  the `defaultModel`, and refuses a model it does not price with `llm.model`; a `command` spec gets none. Covered by
  `tests/llm.rs`, with a proptest that every amount of 6 places up to $1,000 survives `Resolved`'s JSON exactly.
- `cicada-agents`: `SecretStore`, whose synchronous `get(name)` answers a `Secret` (printed as `Secret(..)`), none, or
  a `SecretError`; `FolderSecrets` reads `<folder>/<name>`, for Docker's and Kubernetes' secret folders, with a name of
  `A-Za-z0-9._-` that is not `.` or `..`. Nothing reads it yet: the door's container will. Covered by
  `tests/secret.rs`.
- `cicada-sandbox`: `door::decimal`, `door::upstream_base`, `door::PRICE_PLACES` and `door::BUDGET_PLACES` are public
  and outside the feature `door`, with the `url` crate for the URL, so the node checks its catalog by the door's rules.
  `decimal` refuses a value that is NaN or infinite ("is not a number") or negative ("is negative") by name, and the
  door's check of its prices gives the same messages.

- `cicada-agents`: the door's container (ADR 0097, part 7), `DoorContainer`, a container job whose request,
  `DoorRequest`, holds the run's network, the run token, the run's `ResolvedLlm` and its time limit, never the key. Its
  type is the new `Runs::DOOR_TYPE`, by default the run's `TYPE` followed by `.door`, joined at compile time (a compile
  error past 128 bytes: then set it), at the version `R::VERSION` plus `AGENTS_VERSION`. `AgentRuns::door()` gives its
  actor type with the settings of the runs' containers, the prefix followed by `door-` (`agent-door-<id>`, keyed by the
  run's container id), so an `OrphanWatch` or a `LogArchiver` of the agents' prefix never takes a door, and a stop
  grace of at least 10 seconds; it has no output store. The container runs the section's image as user 10001, on the
  run's network as `door` and on the egress network, both attached at its create, with the section's door limits,
  hardened as the agent's, its timeout the run's time limit plus `END_ROOM`; its inputs are `/in/door.json` (`keyFile`
  `key`) and `/in/key` as secret files on a tmpfs `/in` owned by 10001, the key read from the secret store at each
  create, so it is in no state, journal or log. A missing egress network fails its create like any runtime error the
  runtime does not class, retried until the door ends `failed`. Covered in `tests/run.rs` by
  `a_claude_code_run_starts_its_door_before_its_agent`, `the_door_type_defaults_to_the_runs_type_with_door`,
  `an_orphan_watch_of_the_agents_does_not_report_a_door` and the contract snapshot `test.agent-run.door.json`.
- `cicada-agents`: a `claudeCode` run with an LLM section has a door. `AgentRuns::with_secrets(store)` gives the runs
  their `SecretStore`. Right after its check, the run's new step `secret` reads the section's `keySecret` once without
  keeping it and saves a random run token, so every turn and the door's request have the same one; no store, no such
  secret, or the store's error ends the run `notStarted` with the new `EndReason::Door` and a message naming the secret
  and the error, before any pool is asked and with no container. After the pools, `door` creates and starts the door
  as the run's child, pinned to the place's node like the agent, without waiting for it to be up. After the agent's
  end, on `noEnd` and on cancel, the run stops the door (`doorStop`), waits at most 2 minutes for its end (`doorEnd`;
  past it the run goes on and logs one warning) and removes it after the agent (`doorRemove`); a cancel between `door`
  and `start` stops and removes the door. A door that ended by itself (`exited`, `failed` or `timedOut`) makes a run
  whose agent ended otherwise than `completed` or `notStarted` answer `failed` (`door`), with the door's `code`,
  `kind`, `message` and `logTail` and the agent's `outputs`, `usage`, `session`, `model`, `lastSeq` and `changes`; a
  `noEnd` keeps its reason. A `command` run never has a door, whatever a host's policy answers, nor a run set up before
  0.37.0 (its saved `setup` has no `door`) or one whose saved check has no section. The run's contract changes with
  `EndReason`; its snapshot is recorded again at the same version. Covered in `tests/run.rs` by
  `the_door_is_stopped_after_the_agent_and_both_are_removed`, `a_missing_secret_ends_the_run_before_its_pools`,
  `a_run_replayed_after_its_secret_step_keeps_its_token`,
  `a_run_set_up_before_the_upgrade_or_checked_without_a_section_has_no_door`, `a_command_run_has_no_door`,
  `a_cancel_before_the_agent_stops_and_removes_the_door`, `a_cancelled_run_stops_and_removes_its_door_too`,
  `a_run_without_its_agents_end_stops_and_removes_its_door`, `a_door_that_does_not_end_is_removed_and_the_run_answers`,
  `a_door_that_ends_by_itself_fails_a_run_that_did_not_complete` and `a_run_failed_by_its_door_keeps_the_agents_changes`,
  and the unit test `a_door_that_ended_by_itself_fails_a_run_that_did_not_complete` in `end.rs`.
- `e2e`: the suite builds the `door` target as `cicada-rs-e2e-agent:door` and the test image `e2e/images/fake-claude`,
  the `claude-code` image whose `claude` asks `door:8080/ready`, as `cicada-rs-e2e-agent:fake-claude`. The step
  `a_claude_code_runs_door_answers_on_its_run_network_only` of `AgentRunDockerTest` makes the egress network with the
  suite's label, runs a Claude Code run of the fake, finds the door on the run's network as `door` and on the egress
  network, not answering on its address there, and the door's `204` in the run's outputs, and nothing of the run left.
- `cicada-sandbox`: the run file's optional `door` (`RunFile.door`, a `DoorAccess` with `url` and `token`; `format`
  stays 1). Its URL is `http://<host>:<port>` with no path (`DoorAccess::authority`), any other ends the run
  `badInput`. With a door, after every `badInput` check and whatever the harness, the runner asks the door `GET /ready`
  over plain HTTP/1.1 every 500 ms, each try at most 2 seconds with the host looked up again, until a `204`; past 5
  minutes the run ends `runnerFailed` with "the door did not answer GET /ready within 5 minutes" on stderr and in
  `end.json`, and a SIGTERM while it waits ends it `stopped`, the program never started. Claude Code then gets
  `ANTHROPIC_BASE_URL` set to the door's URL and `ANTHROPIC_API_KEY` to the run token, over any of the image's or the
  runner's, and no `ANTHROPIC_AUTH_TOKEN` or `CLAUDE_CODE_OAUTH_TOKEN`; a `command` program gets none of it.
  `RunContext` gains `env_remove` (a field and a builder method), the variables the harness takes out of the program's
  environment. Covered by the unit tests of the wait in `ready.rs` and, in `tests/runner.rs`, by
  `claude_code_starts_once_the_door_is_ready_with_the_door_as_its_only_key`,
  `a_command_run_with_a_door_waits_and_gets_none_of_it`, `without_a_door_claude_code_keeps_the_runners_environment`,
  `a_stop_while_waiting_for_the_door_ends_stopped` and `a_bad_door_url_is_bad_input`.
- `cicada-agents`: a Claude Code run's agent reaches the LLM through its door. `ContainerRequest` gains `door_token:
  Option<String>` (`doorToken`, written only when set), which the run's `start` step fills with the token its `secret`
  step saved, so every replay sends the same; the agent's `/in/run.json` names the door `http://door:8080` with it. A
  request saved without one, of a run without a door or saved before, writes no door, and its Claude Code starts as
  before. The agent gets no part of the real key in its request, environment or files. The container's contract
  changes; its snapshot is recorded again at the same version. Covered in `tests/run.rs` by
  `the_agents_run_file_names_the_door_and_the_token_not_the_key`, `a_run_replayed_after_its_secret_step_keeps_its_token`
  and `a_request_saved_without_a_door_token_writes_no_door`.
- `e2e`: the fake `claude` image sets `ANTHROPIC_API_KEY=image-key`; the fake asks the door that `ANTHROPIC_BASE_URL`
  names `GET /v1/models` with the key it got and with another. The step
  `a_claude_code_runs_door_answers_on_its_run_network_only` of `AgentRunDockerTest` finds that key to be the run token,
  the door's `404` to it (the token passed, the path is refused) and `401` to the other, and no part of the test's key
  in the agent container's environment, Claude Code's or `/in/run.json`.
- `cicada-sandbox`: the door's egress (ADR 0097, part 7). `DoorFile.egress` lists `EgressHost`s (`host`, `port` 443
  by default, `private` false by default), not written when empty, so `door.json` stays format 1; `DoorFile::egress`
  adds one. A host is a DNS name (letters, digits, `-` and `.`, at most 253 characters, a last label not all digits)
  or `*.` and one, which matches every name below it but not itself; names are compared lowercase without a trailing
  dot. `EgressHost::check`, outside the feature `door` for the node's catalog, refuses a bad name, port 0 and
  `private` on a `*.` entry; the door exits 2 on such an entry. On its listener the door answers `CONNECT name:port`
  with the run token as the password of `Proxy-Authorization: Basic` (any user) with `200` and relays the connection
  both ways unread. It answers `407` with `Proxy-Authenticate: Basic realm="door"` without the header (not counted)
  and with another token (`egressToken`); `403` for an IP address or a name and port no entry matches (`egressHost`),
  for a name none of whose addresses is allowed (`egressPrivate`) and for a request in absolute form, plain HTTP
  (`egressPlainHttp`); `503` past `door::TUNNELS`, 64 tunnels at once (`egressBusy`), or once it stops (`stopping`);
  `502` for a name that does not resolve and `504` when none of the first 3 allowed addresses answers, each within 10
  seconds, neither counted. A refusal's message says why, such as `the door refuses: <host>:<port> is not a host the
  run may reach`; its rule is counted in `usage.json`. It resolves each name itself, as absolute (with a trailing
  dot, so no search domain is tried), and connects only to the allowed addresses: global ones by IANA's
  special-purpose registries, and with a matching entry's `private` also RFC 1918, `100.64.0.0/10` and `fc00::/7`;
  IPv4 in IPv6 is checked as IPv4. Every request in absolute form is refused, the door's own endpoints included, so
  a client reaches those directly, not through its proxy. `DoorUsage.egress`, an `EgressUsage` with `tunnels`
  (opened) and `refusedHosts` (per refused name or IP address, at most `door::REFUSED_HOSTS`, 32, and no name that
  fails the rule), is there once the config lists a host or a `CONNECT` came, and read as none when absent. Tunnels
  are not priced; the door's stop waits up to its 5-second grace for them, then cuts them. Covered by the unit tests
  of `door/egress.rs` and `door/proxy.rs`, by `tests/egress.rs`, on loopback through the door's hidden test seam
  (`Door::with_seam`), and by `a_bad_config_exits_2_before_it_listens` in `tests/door.rs`.
- `cicada-agents`: a run's budget. A `claudeCode` spec's `budget` is USD of at most 6 decimal places, read by the
  door's own rule (7 places or a negative amount fail to parse). `LlmBudget` gains `max: Option<u64>`; `Catalog::new`
  fails with the entry `llm.budget` when it is under `default`. The catalog gives the run the spec's budget, or
  `default` without one, and refuses with the new rule `llm.budget` a budget of 0, over `max`, or over `default` when
  there is no `max`: one cap for the catalog, not per author group as ADR 0097 first had it. Covered in `tests/llm.rs`
  by `a_budget_within_the_maximum_is_the_runs`, `a_budget_of_0_or_above_the_maximum_is_refused`,
  `a_budget_of_7_places_fails_to_parse`, `a_maximum_below_the_default_fails_the_catalog` and
  `a_hosts_budget_through_resolved_llm_new_has_the_same_rule`.
- `cicada-agents`: a run reads what its door counted. The door's container keeps its `/out` (at most 16 entries and
  2 MiB) in `AgentRuns`' output store under its container's name, `AgentRuns::door()` now having the store. After
  `doorEnd` the run's new step `doorRead` reads the door's `/out/usage.json`, at most 1 MiB, a store error tried three
  times a second apart, into `RunEnd.llm`, a new `LlmUsage`: the `requests` per endpoint, the `refusals` per rule, each
  model's tokens, server-tool requests and cost (`LlmModelUsage`), the total `costNanoUsd` and `budgetExceeded`; also
  on `noEnd`. A missing, too large or bad file, or one whose `format` is not 1, leaves the end without `llm`, is saved
  with its cause and logged once as a warning. `RunEnd.usage`, Claude Code's own report, stays. A run whose saved
  `setup` has no `usage` (set up before this) reads none. Covered in `tests/run.rs` by
  `the_ends_llm_is_what_the_door_counted`, `no_readable_usage_file_leaves_the_end_without_llm`,
  `a_store_error_in_the_usage_read_is_retried` and `a_run_set_up_before_the_usage_does_not_read_it`, and the unit
  tests of `usage.rs`.
- `cicada-agents`: the outcome `RunOutcome::BudgetExceeded` (ADR 0097). When the door's usage says `budgetExceeded`, a
  run that would end `failed` with the reason `programFailed`, or `invalidOutput`, ends `budgetExceeded` with no
  `reason` and every other field of that end; every other end keeps its outcome and reason, its `llm` saying
  `budgetExceeded`: `completed`, and `failed` for `container`, `door`, `noEnd` and the rest. Covered in `tests/run.rs` by
  `a_spent_budget_ends_budget_exceeded`, `a_completed_run_past_its_budget_stays_completed` and
  `another_failure_past_the_budget_keeps_its_reason`, and in `end.rs` by
  `a_spent_budget_replaces_program_failed_and_invalid_output` and `a_spent_budget_keeps_every_other_end`.
- `cicada-agents`: a run's egress profile and the trifecta rule (ADR 0097, parts 1 and 2). `RunSpec.egress` names a
  profile of the catalog, refused by the spec's own check with the new rule `egress.name` after `checkout.mount`.
  `CatalogConfig.egress` holds the profiles by name, each an `EgressProfile` with its `hosts`, `EgressEntry`s (`host`,
  a DNS name or `*.` and one, `port`, 443 by default, and `private`), and its `marks`. `Catalog::new` fails with the
  entry `egress.<name>` for a profile without hosts, with a host the door's `EgressHost::check` refuses, or, with an
  LLM section, with the upstream's host on any port. The catalog refuses an unknown profile with `egress.unknown`
  after `mount.unknown`, and as its last rule refuses with `trifecta`, naming the parts, a spec whose mounts and
  profile bring all three of the new `Mark`s, `private`, `untrusted` and `exit`. `MountConfig.marks`
  defaults to `[private]`; a profile without `marks` counts as `untrusted` and `exit`, and `private` too when an entry
  allows private addresses; a profile always counts as `exit`. `Resolved` gains `egress`, a `ResolvedEgress` with the
  profile's name and hosts, and `marks`, a `Marks` that lists the parts behind each mark, whose public `check` is the
  rule. Covered by `tests/egress.rs` and `an_egress_profile_round_trips_and_a_bad_name_is_refused` in
  `tests/spec.rs`.
- `e2e`: the step `a_claude_code_runs_door_answers_on_its_run_network_only` of `AgentRunDockerTest` finds the run's
  `llm` read through the real `FolderOutputStore`: the fake `claude`'s refused path and wrong token, one each, nothing
  sent upstream, and the door's `usage.json` kept under its name.
- `cicada-agents`: a Claude Code run uses its egress profile (ADR 0097, part 7). `DoorRequest.egress`, the profile's
  `EgressEntry`s from the saved check, not written when empty, so a replay gives the door the same hosts, goes into
  `/in/door.json`'s `egress`. The spec's own check refuses a `command` spec with a profile with the new rule
  `egress.harness`, after `egress.name`: only a Claude Code run has a door. The run's check refuses, with the new rule
  `egress.invalid` and the cause, a `claudeCode` spec whose resolved profile has a host the door's `EgressHost::check`
  refuses or the LLM upstream's host on any port, as a host's own policy may answer one the catalog would not load.
  `RunEnd.egress`, a `RunEgress` with `tunnels` and `refusedHosts`, is what the door's proxy did, read with the usage
  by `doorRead`, whose saved result keeps it (none when an older step saved none, or the door wrote no `egress`); the
  refusals by rule, `egressHost` and `egressPrivate` among them, stay in `llm.refusals`. Covered in `tests/run.rs` by
  `the_door_gets_the_profiles_hosts`, `a_run_replayed_after_its_check_gives_the_door_the_saved_hosts`,
  `a_host_policys_bad_profile_is_refused_with_the_cause` and `the_ends_egress_is_what_the_doors_proxy_did`, by
  `a_command_spec_with_a_profile_is_refused` in `tests/spec.rs`, and by `a_read_without_egress_has_none` in `usage.rs`.
- `cicada-sandbox`: with a door, whatever the harness, the runner sets the program's `HTTPS_PROXY`, `https_proxy`,
  `HTTP_PROXY` and `http_proxy` to `http://run:<token>@<door host>:<port>`, over an image's own, and sets `NO_PROXY`
  and `no_proxy` both to one list: the image's entries of the two, merged without duplicates or empty entries, then
  `localhost`, `127.0.0.1` and `::1` when missing, then the door's host, so the agent's own local servers stay direct
  and the calls to the door itself never go through a proxy, which the door refuses; without a door it sets none.
  Claude Code's `settings.json` sets `skipWebFetchPreflight` in every run, as WebFetch would ask `api.anthropic.com`,
  which no profile may list, and refuse every page without an answer. The pinned Claude Code 2.1.346 was recorded
  honouring both (`openspec/changes/sandbox-egress-run/recording.md`). Covered by
  `a_run_with_a_door_points_the_program_at_its_proxy`, `both_no_proxy_names_get_the_images_lists_merged` and
  `a_run_without_a_door_sets_no_proxy_variable` in `tests/runner.rs`.
- `e2e`: the step `a_runs_egress_passes_a_listed_host_only` of `AgentRunDockerTest` serves HTTP on the egress network
  under two names, which the test profile lists with and without `private`; the fake `claude`, whose image gains curl,
  asks for both and an unlisted name through the proxy the runner gives it: the first passes, the second is refused
  `egressPrivate`, the third `egressHost`, and the run's end counts one tunnel and the two names. When a check of the
  door's usage fails, the class's message gives the door actor's phase, errors, end and pending end. The fake
  `claude` image's build installs curl from Debian's apt mirror, so it needs network access.
- `cicada-agents`: a Claude Code run's server tools (ADR 0097, parts 2 and 7). `LlmConfig.server_tools` holds the
  API's server tools by the type prefix the door lets through, such as `web_search` for Claude Code's WebSearch, each
  a `ServerToolConfig` with its `marks`, `[untrusted, exit]` by default and always counted as `exit`
  (`counted_marks`). `Catalog::new` fails with the entry `llm.serverTools.<key>` for a key that is not lowercase
  letters, digits and `_`, or that is the start of another (`web` beside `web_search`), which the door would let
  through under the shorter one's marks. `HarnessSpec::ClaudeCode` gains `server_tools` (`serverTools`, not written
  when empty), names of the catalog's server tools; the catalog refuses an unknown one with the new rule
  `llm.serverTool` after `llm.model`, uses a name given twice once, and adds each one's marks as `serverTool <name>`.
  `trifecta` moves to the catalog's last rule, after `llm.budget`, so every part is looked up before the marks are
  judged. `ResolvedLlm.server_tools` (not written when empty, so a run saved before has none) goes into
  `/in/door.json`'s `serverTools`; `ResolvedLlm::new` sets none, and `ResolvedLlm::server_tools(config, names)` sets
  them for a host's own policy, refusing a name the section does not hold. `ResolvedLlm::check`, and so the run's
  check (`llm.invalid`), refuses a server tool that is not lowercase letters, digits and `_`. A server tool has no cap
  of its own: the door counts each request at the model's `serverToolRequest` price against the budget. The run's,
  the agent container's and the door's contracts change; their snapshots are recorded again at the same version.
  Covered by `tests/server_tools.rs`, `the_door_gets_the_runs_server_tools` and
  `a_host_policys_bad_server_tool_is_refused_with_the_cause` in `tests/run.rs`, and the rustdoc example of
  `LlmConfig`.
- `cicada-agents`: a run's tools from MCP servers (ADR 0097, parts 1, 2 and 7). `CatalogConfig.mcp` (not written
  when empty) holds the MCP servers by name, 1 to 32 lowercase letters, digits and `-`, not `app`, which is kept for
  the app's own tools; no `_`, so the first `__` of the door's `<server>__<tool>` ends the server. Each is an
  `McpServerConfig` with its `url`, kept as written and checked by the door's `upstream_base` (`https`, or `http` to a
  loopback address), an optional `secret`, the name of the secret whose value the door will send as `Authorization:
  Bearer`, and its `tools`, at least one, by the name the server lists, 1 to 64 letters, digits, `_` and `-`, and no
  longer than Claude Code's `mcp__door__<server>__<tool>` allows within the API's 64 characters. Each tool is an
  `McpToolConfig` whose `marks` are required, as the catalog cannot see what a server's credential opens; none is
  forced, and `[]` is allowed. `Catalog::new` fails with the entry `mcp.<server>` or `mcp.<server>.tools.<tool>`, and
  a tool without marks fails to parse. `RunSpec.tools` (not written when empty) asks for tools as `<server>/<tool>`;
  the spec's own check refuses a bad one with the new rule `tool.name` and a `command` spec's with `tool.harness`,
  after `egress.harness`, as only a Claude Code run has a door. The catalog refuses a server or tool it does not list
  with `tool.unknown`, after `egress.unknown`, uses a tool given twice once, and adds each one's marks as
  `tool <server>/<tool>`. `Resolved.tools` (not written when empty, so a run saved before has none) holds a
  `ResolvedServer` (`name`, `url`, `secret`, `tools`) per server, in the catalog's order; `Resolved::new` sets none.
  The run's check refuses a server that the catalog's rules refuse, `app` included, with `tool.invalid` and the
  cause, whatever the harness. The run's and the agent container's contracts change; their snapshots are recorded
  again at the same version. Covered by `tests/mcp.rs`, `a_host_policys_bad_server_is_refused_with_the_cause` in
  `tests/run.rs`, and the rustdoc example of `McpServerConfig`.
- `cicada-agents`: the app's own tools (ADR 0097, parts 7 and 9). A host implements `ToolProvider` (`tools()`, a list of
  `ToolDef`, each with its name, 1 to 64 of `A-Z a-z 0-9 _ -` checked by `ToolDef::new`, its description and its input
  schema; and `call(ToolCall)`, with the run's address, the tool and its input, answering a value or a `ToolError`), and
  merges `AgentRuns::tools_router(provider, secret)`: `POST /agent-runs/<type>/<key>/mcp`, which serves the provider's
  tools to the run's door as MCP over streamable HTTP (`2025-06-18` and `2025-03-26`), JSON only and without a session.
  `tools/list` gives all of the provider's tools; `tools/call` calls one with the run from the path, the key decoded
  once, and answers its value as a text content, an object also as `structuredContent`, and its error with `isError:
  true`; an unknown tool is JSON-RPC `-32602`, another method `-32601`, `GET` `405` and a body over 4 MiB `413`; a
  request whose `MCP-Protocol-Version` it does not speak is answered by its method, as if absent. The route reads the
  secret from the store of `with_secrets` at each request, trimmed at both ends, and takes it as `Authorization:
  Bearer`, compared in constant time, else `401`; a store that fails, has no such secret or holds one under 32
  characters gives `503`, logged without the value at most once a minute, and without `with_secrets` every request is
  `503`, logged when the router is built; a secret's name that `FolderSecrets` would refuse is logged when the router is
  built too, and with `FolderSecrets` the store's own read then refuses it, so each request gets `503`. A key the run
  type refuses is `404`, saying so. A call may arrive twice, so a tool is kept safe to repeat. Covered by
  `tests/app_tools.rs` and the rustdoc examples of `ToolProvider` and `tools_router`.
- `cicada-sandbox`: the door's MCP endpoint (ADR 0097, part 7). `DoorFile.mcp` lists `McpServer`s (`name`, `url`,
  `credential_file` as `credentialFile`, optional, and `tools`), not written when empty, so `door.json` stays format 1;
  `DoorFile::mcp` adds one, `McpServer::new`, `credential_file` and `tool` build one. The door exits 2 for a name that
  is not 1 to 32 lowercase letters, digits and `-`, a name given twice, a URL that breaks `upstream_base`'s rule (used
  as written), a credential file that is not below the input folder or cannot be read, no tools, a tool that is not 1 to
  64 of `A-Z a-z 0-9 _ -`, or a tool given twice; `McpServer::check` holds the rule outside the feature `door`. On its
  listener `POST /mcp` speaks MCP's streamable HTTP transport, `2025-06-18` and `2025-03-26`, answering JSON only, with
  no session of its own: `initialize`, `ping`, `tools/list` and `tools/call`; a notification is `202`; another method
  JSON-RPC `-32601`, `GET` and other HTTP methods `405`, none of them counted; a request whose `MCP-Protocol-Version` it
  does not speak is answered by its method, as if absent, so the pinned Claude Code's first request, `server/discover`
  asking `2025-11-25`, is `-32601` and it goes on to `initialize`. The run token goes as `Authorization: Bearer` only:
  without it or with another `401` (`mcpToken`). A body over 4 MiB is `413` and one that is not one JSON-RPC message
  `400` (`body`). `tools/list` holds only the run's tools, each named `<server>__<tool>` with the server's own
  definition; the servers whose tools the door does not hold yet are asked all at once within 30 seconds, at most 10
  pages each, and each list it got is kept for the run; a server that fails is left out, logged, and asked again at the
  next list, and a tool a server does not offer is left out and logged. A `tools/call` of a name outside the run's tools
  is JSON-RPC `-32602` (`mcpTool`); else it goes to its server under the server's own name with the arguments as they
  came and the credential, its trailing whitespace trimmed, as `Authorization: Bearer` (none without a credential file),
  and the server's result or JSON-RPC error comes back as it came. Each server has one MCP session for the run, opened
  on first use; when it answers `404` to the session, the door opens a new one and sends the request again, once. A
  server's answer may be JSON or an SSE stream, read to the response; its notifications are dropped. At most
  `door::MCP_PLACES`, 8, calls run at once, more wait; after the stop none starts (`503`, `stopping`) and one under way
  gets the 5-second grace, after which it is counted among its tool's errors. A server the door cannot reach, a redirect
  (never followed), an answer over 4 MiB or a call over 120 seconds is a tool error naming the cause (`isError: true`);
  neither a tool error nor the log holds the server's URL, whose path may hold a key, and a server's own error is cut in
  the log. `DoorUsage.mcp`, per `<server>/<tool>`, an `McpToolUsage` with `calls` and `errors` (the door's own tool
  errors), is there once the config lists a server, and read as none when absent. The `404` of another path names `/mcp`
  too. Covered by the unit tests of `door/mcp.rs`, by `tests/mcp.rs` (17 tests, on loopback before fake MCP servers; the
  time limits shortened in real time through the door's hidden `Door::with_mcp_times`), and by
  `a_bad_config_exits_2_before_it_listens` and `an_mcp_servers_url_path_reaches_neither_the_agent_nor_the_log` in
  `tests/door.rs`.
- `cicada-containers`: `Inputs::stored`, a list of `StoredCopy` (`outputs`, `path`, `to`, `bytes`): files of the
  actor's output store copied into the container. The create step reads each with `read_file` after the spec and the
  inputs are built and before anything is pulled, ensured or created, and writes it with the other files, mode
  `0o644` whatever its stored mode. A file the store no longer holds, one of another size than `bytes`, a read the
  store refuses (`Invalid`) and an actor without a store end the container `failed` as `notStarted`, naming the file
  (and both sizes) and making nothing; any other store error counts as a runtime error and backs off. The actor's
  messages and state do not change, so `CONTAINER_VERSION` stays. Covered by the `stored` tests of
  `tests/outputs.rs` and `a_stored_files_target_follows_the_files_rules`.
- `cicada-agents`: stored inputs (ADR 0104). `RunSpec.stored_inputs` (`storedInputs`, not written when empty) maps a
  name in `/in` to a `StoredInput` (`outputs`, an earlier run's `RunEnd.outputs`; `path`, a file under its `/out`).
  The spec's own check refuses more than 16 (`input.count`), a bad or reserved name (`input.name`,
  `input.reserved`), a name also in `inputs` (`input.name`), an `outputs` that is not a container name
  (`input.outputs`) and a path that is not 1 to 8 names joined by `/` (`input.path`). `Limits.input_bytes`
  (`inputBytes`) and `PartialLimits.input_bytes` cap the stored inputs' bytes: 16 MiB in the catalog's default and
  maximum when the config leaves it out, and from `Limits::new`; 0 allowed, which refuses any; over the author's
  maximum `limits.input`. Each run writes its record `/cicada/run.json`, `{"format": 1, "marks": …}`, under its
  outputs key in its `check` step once the check resolves; the check lists each named key once before the policy, and
  refuses a key without the runs' prefix or without a record of at most 64 KiB, read capped, that parses with
  `format` 1 (`input.outputs`), and a file the listing does not have (`input.missing`); after the policy, stored
  inputs over the run's `inputBytes` (`input.size`). Each stored input adds the part `input <name>` to the
  `private` and `untrusted` marks its producer's record holds, never to `exit`, and the run checks the trifecta rule
  again. The copies are saved with the check and given to the container as `ContainerRequest.stored` (not written
  when empty). A store error while listing, reading a record or writing the run's own ends the run `notStarted` with
  the new reason `EndReason::OutputsUnavailable` (`outputsUnavailable`), without a retry. A run whose check was saved
  before keeps it and writes no record, so its outputs cannot be named. The run's and the agent container's
  contracts change; their snapshots are recorded again at the same version. Covered in `tests/spec.rs`,
  `tests/catalog.rs` and `tests/run.rs` (`one_run_feeds_the_next` to `no_way_out_passes_along`), and by the step
  `one_run_feeds_the_next` of `AgentRunDockerTest`.
- `cicada-agents`: a run uses its tools (ADR 0097, part 7). `DoorRequest.mcp` (not written when empty, so a request
  saved before has none) holds the run's `ResolvedServer`s from its saved check; the door's `door.json` lists each with
  its tools and, for one with a secret, `credentialFile` `mcp-<server>.key`, and the door gets `/in/mcp-<server>.key`,
  the secret's value trimmed of whitespace at both ends, as a secret file beside the key. The `secret` step reads the
  key and each server's secret once, without keeping them; a store without one, or that fails, or a secret that is empty
  once trimmed, ends the run `notStarted` (`door`) naming the secret, and so do the door's files over the 1 MiB of its
  `/in` together, each counted in whole 4 KiB pages of that tmpfs, naming their size, before any pool is asked. The
  run's check also refuses a server given twice and a tool given twice in one server (`tool.invalid`), which the door
  would refuse. `RunEnd.mcp`, a `RunMcp` whose `tools` map each `<server>/<tool>` to `ToolCalls` (`calls`, `errors`),
  comes from the door's `usage.json` (not written when none); a `doorRead` saved before reads as none. The run's and the
  door's contracts change; their snapshots are recorded again at the same version. Covered by
  `the_door_gets_the_servers_and_their_credentials`, `a_missing_credential_ends_the_run_before_its_pools`,
  `door_inputs_over_their_bound_end_the_run_before_its_pools`,
  `door_inputs_over_their_bound_by_their_pages_end_the_run_before_its_pools`,
  `an_empty_secret_ends_the_run_before_its_pools`, `a_replayed_run_gives_its_door_the_saved_servers`,
  `a_host_policys_bad_server_is_refused_with_the_cause` and `the_ends_mcp_is_what_the_door_called` in `tests/run.rs`,
  and `a_doors_mcp_calls_are_read_per_tool` in `usage.rs`.
- `cicada-sandbox`: with a door, the runner adds the server `door` to Claude Code's MCP config beside `cicada`:
  `{"type": "http", "url": "<door>/mcp", "headers": {"Authorization": "Bearer <token>"}}`; without a door only
  `cicada`. Claude Code names the door's tools `mcp__door__<server>__<tool>`. The pinned Claude Code was recorded
  against a listener standing for the door (the `recording.md` of the change `sandbox-mcp-run`): it reaches
  `/mcp` straight with the token, takes the door's `2025-06-18` and its `405` to `GET`, and waits for the tool list
  before its first turn. Covered by `claude_codes_mcp_config_holds_the_door_with_a_door` in `tests/runner.rs`.
- `e2e`: the step `a_runs_tools_go_through_its_doors_mcp` of `AgentRunDockerTest`: a catalog server at a `.invalid`
  host with a secret and one tool; the door gets the trimmed secret as `/in/mcp-remote.key`, and the fake `claude`,
  which now asks the door's `/mcp` from its MCP config when its prompt says `mcp` (`e2e/images/fake-claude/mcp.mjs`),
  sees no tool listed, a tool error for the listed tool and `-32602` for another; the end counts the call, its error
  and the refusal.
- `cicada-agents`: the app's tools in the catalog and the run (ADR 0097, parts 7 and 9). `CatalogConfig.app`, an
  `AppToolsConfig` (`url`, `secret`, `tools`), not written when none: `url` is `http` or `https` to any host, the app's
  own node on the host's network, with no user, query or fragment; `secret` is required, a secret's name, and the same
  the host gives `tools_router`; `tools` holds at least one tool with its marks, by the rules of an MCP server's
  (Claude Code names them `mcp__door__app__<tool>`). `Catalog::new` refuses a bad one (`app`, `app.tools.<tool>`); one
  without a secret or tools fails to parse. A spec's `app/<tool>` resolves from the section into `Resolved.app`, a
  `ResolvedServer` named `app` with the section's URL and secret and the tools asked, apart from `Resolved.tools`; a
  tool the section does not list, or a catalog without one, is `tool.unknown`; each tool's marks count as
  `tool app/<tool>`. The run's check refuses app tools that break the section's rules, a missing secret and a URL with
  a query included, with `tool.invalid`, whatever the harness. The run gives its door the server `app` last in
  `DoorRequest.mcp`, at `<url>/agent-runs/<type>/<key>/mcp`, the URL's trailing `/` dropped and the key
  percent-encoded, with the app's secret as `mcp-app.key`. The run's, the agent container's and the door's contracts
  change; their snapshots are recorded again at the same version. Covered by the app tests of `tests/mcp.rs`, and by
  `a_host_policys_bad_app_section_is_refused_with_the_cause` and `the_door_gets_the_apps_server_at_the_runs_route` in
  `tests/run.rs`, and the rustdoc example of `AppToolsConfig`.
- `cicada-sandbox`: the door takes plain HTTP to any host for the MCP server named `app`, the app's own node; every
  other server keeps `upstream_base`'s rule. Covered by `only_the_app_may_be_plain_http_to_any_host` in
  `door/mcp.rs`.
- `e2e`: the step `the_apps_tools_go_through_its_doors_mcp` of `AgentRunDockerTest`: the test process serves
  `tools_router` with a provider of `echo` and `other` on its loopback, which the door reaches at
  `host.docker.internal` (Docker Desktop and OrbStack); the catalog's app section names `echo`, and the fake `claude`
  sees only `app__echo`, gets its answer with the run's address, and `-32602` for `app__other`, which never reaches the
  app; the end counts the call under `app/echo`.
- `cicada-agents`: `ActorTools` (ADR 0097's `ActorTool`), the ready-made `ToolProvider` whose tools are answered by
  actors. `ActorTools::new(system).tool(def, limit, closure)` adds a tool: the closure gets the `ToolCall` and a
  `ReplyRoute<ToolReply>`, and gives the target, any `ActorRef`, with its message, or a `ToolError` the agent gets as
  it is; `.tool` refuses a limit under 1 second or over 110 seconds, below the door's 120 per call, and a name added
  twice. Per call it creates an inbox of the new ready-made type `cicada.tool-inbox` (`ToolInbox`, `ToolInboxActor`,
  `ToolInboxMsg`, `ToolInboxState`; hosted with `.host(ActorTools::inbox())`) at a random key, sends it `expire`
  delayed by the limit and ten minutes, sends the target its message, and reads the inbox every 200 ms: a
  `ToolReply::Result` (`{"type": "result", "value": …}`) is the tool's value, a `ToolReply::Error`
  (`{"type": "error", "message": "…"}`) a tool error with its text, and no reply within the limit the tool error "no
  answer came within 30 seconds". The inbox keeps the first reply, ignores later ones and stops itself at `expire`; a
  reply after that fails the replying turn, so a target that may reply late replies from a turn of its own. An inbox
  whose `expire` cannot be sent is deleted. A failing create or send is a tool error naming the step; the cause is
  logged, never answered. The inbox's contract is `docs/reference/contracts/cicada.tool-inbox.json`, checked for drift
  by `the_inbox_contract_matches_its_reference`. Covered by `tests/actor_tools.rs` and the rustdoc example of
  `ActorTools`.
- `e2e`: the step `the_apps_tools_go_through_its_doors_mcp` serves an `ActorTools` whose `echo`, `lookup` and `other`
  go to a desk actor: `echo`'s answer is unchanged, and `lookup`'s error reply reaches the agent as a tool error
  (`no such order`); the end counts both calls under `app/echo` and `app/lookup`.

### Fixed

- `cicada-containers`: `DockerRuntime::start_with_files` (and `start` of a container made with `secret_files`) read the
  stdin attach to its end after writing the files, but Docker may hold a `StdinOnce` attach open until the container
  stops. A start of a container that kept running then lasted as long as the container: on OrbStack 13 to 30% of such
  starts. The container actor runs one turn at a time, so its `Stop`, `Remove` and deadline waited behind the start
  until its 35-minute turn limit. The hang has been there since 0.28.1, for every host whose containers with secret
  files run for more than a moment; in this release it was found through the agent run's new door, whose run lost the
  door's usage when the door's start hung. The start now returns once it has written the files and closed its side of
  stdin; files that did not arrive are still the wrapper's to report, with exit 1 before the command. Covered by the
  step `long_running_containers_with_secret_files_start_within_10_seconds` of `ContainerDockerTest`, twenty starts of
  containers that run for 5 minutes, each within 10 seconds.

## 0.36.3 — 2026-12-12

A host reads an agent run's transcript from a `seq`: live on the run's node, from the stored log elsewhere, and whole
after the end, and serves it to a browser as Server-Sent Events from a router it merges. The agent containers' logs are
stored without `delta` events. A run on a Git checkout can give back its changes as one patch against the commit.
Projections (ADR 0102): an app declares a function from one actor to rows, every node with a store that declares it
keeps the rows current soon after each commit, and the app reads them in pages, as do clients over HTTP and operators
on the command line; both SQL stores gain the additive migration 14 for them. An operator removes a projection the app
no longer declares with `cicada delete projection`, and a page hears when to read a projection again from
`GET /projections/{name}/changes`. **Every node runs 0.36.3 before any node declares a projection**:
a node of an earlier version deletes an actor without its projection data. The agent sandbox's binary gains
`cicada-sandbox door`, the LLM half of a run's door: behind the run token it swaps in the real key, lets through only
what the run may use, streams the answer back, counts what each answer costs and keeps the run to its budget, writing
the usage to `/out/usage.json`; no run starts it yet.

### Added

- `cicada-agents`: `AgentRuns::transcript(system, run, from_seq)` gives a run's events as a stream of
  `TranscriptLine { seq, line }`, each `seq` once and in order, the line as the agent container wrote it, or `None` for
  an absent run (ADR 0103). After the run's end it reads `/out/transcript.jsonl` from the output store, whole and
  without `delta`, else the stored log, and ends. While the run works, on its node (its container pinned here or not
  pinned) it reads the stored lines up to the store's cursor and then follows the container from that cursor,
  `delta`s included; it follows again after a follow ends while the container runs, and looks again every interval
  while the container is not running yet. Elsewhere, past `MAX_FOLLOWS` (32) follows per `AgentRuns`, or on a runtime
  that cannot follow, it reads the store every interval until the run ends. A run waiting for its container is looked
  at every interval. An `Unavailable` of the output store, a `DaemonUnavailable` of the runtime, an unavailable actors'
  store, or a broken follow, is tried again after 1 second, doubling to 30; the sixth in a row, and any other error,
  is the stream's last item (`TranscriptError`). `AgentRuns::archiver(settings)` gives the `LogArchiver` of the runs'
  containers and keeps its interval for the readers (2 seconds without it). The container actor and the archiver now
  store the containers' logs without the stdout lines that are `delta` events; stderr lines and every other line stay
  as they came. Covered by `tests/transcript.rs` and the step `a_runs_transcript_is_read_while_it_runs_and_after` of
  `AgentRunDockerTest`.
- `cicada-agents`: `AgentRuns::transcript_router(system)` gives an axum `Router` with one route,
  `GET /agent-runs/{R::TYPE}/{key}/transcript`, which serves `AgentRuns::transcript` as Server-Sent Events: each event
  as `event: event` with `id: <seq>` and its line as `data`, from `?from=<seq>` (1 without it) or after a
  `Last-Event-ID` header, which wins; `event: end` with `{}` at the transcript's end, or `event: failed` with
  `{"message"}` for the reader's error, and the response ends. A failed lookup of the run is a `200` with one `failed`
  event. A key that does not decode, a key the run type refuses and an absent run are `404` `not-found`; a `from` or
  `Last-Event-ID` that is not a whole number is `400` `bad-request`, both as `application/problem+json`. A keep-alive
  comment follows each 15 seconds without output, with `Cache-Control: no-cache` and `X-Accel-Buffering: no`. The
  router has no auth of its own, and `App::tokens` does not cover it (ADR 0087): the host merges it under an auth
  layer of its own that a browser can pass. It shares the readers' cap of follows, and copies the archiver's interval
  when it is built. `axum` is now a dependency of `cicada-agents`. The route is the host's, so it is not in
  `docs/openapi.json`. Covered by the `the_route_…` tests and `a_client_that_goes_away_frees_its_follow` in
  `tests/transcript.rs`.
- `cicada`: migration 14 of SQLite and PostgreSQL adds the tables `projections` (each version of a projection and
  whether it is complete), `projection_sources` (the creation time and version each projection version handled of each
  source actor) and `projection_rows` (the rows, by source and key, with an `i64` order and string filter fields; on
  PostgreSQL a GIN index on the filters). The private store trait gains their operations, on every store and checked by
  the conformance suite: replacing one actor's rows, written only for a snapshot of the actor's current life not older
  than the last one written and never for a version below a complete one (on PostgreSQL under advisory locks of the
  projection's name and of one of 256 stripes of sources, so a removal of any number of actors takes at most 256);
  listing the actors a version is behind on; completing a version, which removes the older ones; listing the versions;
  and reading rows by filters, in `(order, source, key)` order ascending or descending, in pages. Every removal of an
  actor (a delete, a stop, a delete and create in one commit) removes its projection data in the same transaction. The
  store refuses rows beyond their bounds before any backend: a name of 1 to 128 characters by the rule of a type name
  (`[a-z][a-z0-9._-]*`); keys of 1 to 256 bytes, unique per call; at most 10,000 rows and 16 MiB per actor (filter
  fields counted), 64 KiB per row; at most 8 string filter fields per row, named `[a-zA-Z][a-zA-Z0-9_]*` (so `endedAt`
  is one). Rolling upgrade: every node runs schema 14 before any node declares a projection.
- `cicada-agents`, `cicada-sandbox`: a run on a checkout gives back its changes in `/work` as one binary patch against
  the checked-out commit, untracked files included and ignored ones left out (ADR 0105, which replaces ADR 0097's
  bundle of commits). The spec asks with `changes: true` (`RunSpec::changes`); without a checkout it is refused as
  `changes.checkout`, after `checkout.mount`. The node writes `changes: {maxBytes}` into `run.json` (`RunFile::changes`,
  `Changes`), a quarter of the run's `outputBytes`; an older image refuses the field, so only a run that asks fails
  there, with `badInput`, and the runner itself ends a file with `changes` and no checkout as `badInput`. When the
  program ended by itself, the runner builds the patch in a bare clone of the checkout's mirror in a fresh folder, with
  `/work` as its work tree and an index of its own: it runs nothing the agent's repository configures (no hook,
  filter, driver or fsmonitor) and uses none of its index. Each git has an empty `HOME`, the runner's `PATH`, no
  global or system config and no hooks, runs in a process group of its own that is killed when it ends, and the step
  has 60 seconds of the run's time; as process 1 the runner then kills every other process again. It clears
  `/out/changes/` without following a link and moves in `changes.patch`, which `git apply` applies to the commit; none
  when nothing changed or the patch is over `maxBytes`. The record is `end.json`'s `changes` (`RunnerEnd::changes`,
  `ChangesEnd`: `base`, the full id the checkout resolved, `patch` `written`, `none` or `tooLarge`, and `error`, git's
  stderr cut at 1 KiB, with `patch: none`). A failed step leaves no `/out/changes/`, and the run ends as its program
  did. A stopped run gives back none, and its `/out/changes/` is removed. A nested folder with its own `.git` that is
  not ignored is in the patch as a gitlink; one without a commit fails the step with an `error`. The agent's commits
  and their messages are not kept: only the folder as it is. `RunEnd::changes` (`RunChanges`, `PatchState`) holds the
  record only for an end the node trusts: the container exited, `end.json` matched its exit, and the run ended
  `completed`, `invalidOutput`, or `failed` with `programFailed`; a written patch the output store does not hold is
  `lost`. For a run that asks, the copy of `/out` keeps 1,002 entries and `outputBytes` plus `maxBytes` plus 64 KiB,
  so the patch and `end.json` fit when the agent's own files keep within the usual limits. `AGENTS_VERSION` goes from
  1 to 2, so both agent types' versions rise by one and their registrations are replaced in a rolling upgrade, with no
  host action. Covered by the change tests of `crates/cicada-sandbox/tests/runner.rs` (from
  `committed_and_loose_changes_come_back_as_one_patch` to `a_stop_during_the_step_kills_its_git`), the `changes` tests
  of `crates/cicada-agents/src/end.rs`, `tests/run.rs` and `tests/spec.rs`, and the E2E step
  `a_run_gives_back_its_changes_as_a_patch` of `AgentRunDockerTest`.
- `cicada`: projections (ADR 0102), in the new module `cicada::projection`. A `Projection` names its `NAME`, `VERSION`
  (from 1), `FILTERS` (top-level string fields of a row), its `Row` type, its source types (`sources`) and `rows`, an
  async function from a `SourceActor` (address, state, version, creation time, parent and labels) to `Rows` (`row(key,
  ord, row)`). `ActorSystemBuilder::project` declares it; `initialize` refuses a name or filter the store's bounds
  refuse, `VERSION` 0, a source that is no type name and a name declared twice. A started node runs one runner per
  declared projection, also when it hosts none of the source types: a scan at start, after every `Resync`, every 60
  seconds and when a retry fixed the last failing actor replaces, one actor at a time, the rows of every source actor whose rows were not made from its current
  snapshot, and completes the version once a scan went through all its pages with no actor failing, which removes the
  older versions; between pages and while idle it does the change hints already received, each address once. `rows`
  runs in a task of its own for at most 60 seconds; an error, a panic, a time-out, rows the store refuses or an actor
  it reads as corrupt keep the actor's old rows and are tried again after 1 second, doubling to 5 minutes, and a
  failing actor keeps the version from completing. A store error ends the work under way, and a scan follows after the
  same back-off. A node whose version is below a complete one stops and writes nothing. `ActorSystem::stop` ends the
  runners and aborts the call of `rows` under way. `ActorSystem::rows::<P>()` reads the highest complete version, any
  node's, or `P::VERSION` as far as it is built: `.filter(name, value)` on declared filters, `.descending()`,
  `.after(cursor)`, `.limit(n)` (1 to 1,000, default 100), and `.page()` gives `RowsPage { version, complete, items,
  next }` of `ProjectedRow { source, key, ord, row }`, or a `RowsError` (`Invalid`, `VersionChanged` for a cursor of
  another version, `Store`). `ActorSystem::projections()` gives a `ProjectionStatus` per declared projection: its
  version, the served version, `Building`, `Complete` or `Stopped`, the actors the last scan found behind, the failing
  ones with their error and next try, and the time of the last scan. `TestActors::run_until_idle` runs a scan of each
  declared projection once the turns are idle, until a scan does nothing; a failing actor waits out its back-off on
  virtual time. The pool warning counts one connection per declared projection, also on a node without hosted types.
  Covered by `src/tests/runtime/projections.rs`, `src/tests/projection_reads.rs` (memory, SQLite and PostgreSQL) and
  `tests/projections.rs`.
- `cicada-app`: `App::project(p)` declares a projection on the node of `serve` and of a `worker` on the store, also
  under `--types none`; a worker over HTTP runs none. `serve` and `worker` refuse, before they open the store and with
  exit code 2, a projection whose source type no `App::host` names. Covered by `tests/projections.rs`.
- `cicada`: `ActorSystem::projection(name)` gives a `DeclaredProjection` for a projection this node declares, or
  `None`: its name, version, filters, sources, the JSON Schema of its row (`schema()`), its rows as JSON (`rows()`, a
  `RowsQuery<serde_json::Value>`) and its status. A filter the projection does not declare now fails naming those it
  declares. `cicada::projection::check_name` checks a projection's name by the rule of `Projection::NAME`. Covered by
  `tests/projections.rs`.
- `cicada-axum`: both routers serve the projections the serving node declares (ADR 0102), with the `operator` scope:
  `GET /projections` (each with its `version`, `servedVersion`, `filters`, `sources`, `state`, `behind`, `failing`
  and `lastScanAt`), `GET /projections/{name}?filter=<field>=<value>&order=&cursor=&limit=` (`{version, complete,
  items: [{source, key, ord, row}], next}`) and `GET /projections/{name}/schema` (`{version, schema}`). `400` for a
  field that is no declared filter (naming those that are), a `filter` without `=`, a field twice, a bad `order`,
  `limit` or cursor; `404 no-such-projection` for a name the node does not declare; `409
  projection-version-changed` for a cursor of a version no longer read. The wire types are in `cicada::api`
  (`ProjectionView`, `ProjectionRowsView`, `ProjectionSchemaView` and their parts) and `docs/openapi.json`. Covered by
  `tests/projections.rs`.
- `cicada-client`: `ActorClient::projections()`, `rows(name, &RowsQuery)` and `projection_schema(name)`, `None` for a
  projection the server does not declare and an error for a server without the routes. Covered by
  `tests/projections.rs`.
- `cicada-app`: `cicada get projections` (`NAME VERSION STATE BEHIND FAILING`) and `cicada get rows NAME
  [--filter FIELD=VALUE]… [--desc] [--limit N] [--all]` (`SOURCE KEY ORD ROW`, the row as one line of JSON, with DEL
  and the C1 controls written as JSON escapes, `\u007f`, so the cell stays JSON). A name that breaks the rule of a
  projection's name is a usage error. A page of a version still being built adds a line on stderr; `--all` fails when
  a newer version completes between two pages. Covered by `tests/cli.rs`.
- `cicada`: an operator removes a projection that the app no longer declares (ADR 0102). The private store operation
  `remove_projection(name)` deletes the rows, then the handled snapshots, then the record of every version of the name
  in one transaction, on PostgreSQL under the name's exclusive advisory lock, so a write or a completion of the name in
  progress ends first and one that waited runs after it. `ActorSystem::remove_projection(name)` answers
  `cicada::projection::RemoveProjectionResult`: `Removed { versions }`, `Absent` (no version stored, or a name that
  breaks the rule of `Projection::NAME`) or `Declared`, removing nothing, while this node declares it. The store does
  not know which other nodes declare it: one that still runs it builds it again at its next scan, within 60 seconds.
  Covered by the conformance cases `projections_a_removal_*`, `projections_a_scan_across_the_removal_*` and
  `projections_a_write_against_a_removal_*` on the three stores, the PostgreSQL tests
  `a_write_that_waited_on_a_removal_records_the_version_again_with_its_rows` and
  `a_completion_that_waited_on_a_removal_completes_without_the_removed_rows`, and `tests/projections.rs`.
- `cicada-axum`: `DELETE /projections/{name}` on the full router, with the `operator` scope: `200 {versions}`,
  `404 no-such-projection` when no version is stored (a malformed name included), `409 projection-declared` (a new
  problem type) while the serving node declares it, and `503` when the store is unavailable, a transaction that timed
  out included, which removes nothing. The body is `cicada::api::RemoveProjectionResponse`; `docs/openapi.json` has
  the route. The read-only router has no delete. Covered by `tests/projections.rs`.
- `cicada-client`: `ActorClient::remove_projection(name)`, answering `RemoveProjectionResult` by the problem type, so
  a server without the route (a plain `404`) is an error. Covered by `tests/projections.rs`.
- `cicada-app`: `cicada delete projection NAME`, which prints `projection NAME removed: N versions` and fails for a
  projection the server declares or one with no version stored. Covered by `tests/cli.rs`.
- `cicada`: a projection's hints, sent by the node's own runner (ADR 0102). `DeclaredProjection::changes()` gives a
  `ProjectionChanges` stream of `cicada::projection::ProjectionChange`: first `Resync`; `Changed { source }` after a
  write that replaced a source's rows while this node's version is the one reads serve (a first build included), for
  a source found deleted whatever version it builds, and for a failing actor a scan no longer finds behind because
  another node wrote it; `Resync` when a scan finds that the version reads serve or its completeness changed (this
  node's completion at once), after the scan that follows a store error or a `Resync` of the actor feed, and to a
  reader that lags. A `Stale` write and the writes of a version built beside a complete older one send nothing. The
  stream ends after a last `Resync` when a newer version stops the runner, and when the node stops; while no runner
  runs it ends at once without an item. Under `TestActors` the scans of `run_until_idle` send the hints, with none for
  a deleted source. Covered by `src/tests/runtime/projection_changes.rs`.
- `cicada-axum`: `GET /projections/{name}/changes` on both routers, with the `operator` scope: the hints as
  Server-Sent Events, framed as `GET /changes` frames its own, with `changed` carrying `{"source"}`; `404
  no-such-projection` for a name the node does not declare, and a `200` with an empty body while no runner runs.
  `docs/openapi.json` has `streamProjectionChanges`. Covered by `tests/projections.rs`.
- `cicada-client`: `ActorClient::projection_changes(name)` gives a `ProjectionChangeStream` of
  `cicada_client::ProjectionChange { Changed { source }, Resync }` with the timeouts and errors of `changes`, or
  `None` for `404 no-such-projection`. Covered by `tests/projections.rs` and the unit tests of the stream.
- `cicada-sandbox`: the command `cicada-sandbox door [--in /in] [--out /out] [--listen 0.0.0.0:8080]`, the LLM half of
  a run's door (ADR 0097, part 7), and the module `door`. It reads `<in>/door.json` (`DoorFile`, format 1: the run
  `token`, the `upstream` URL, the `keyFile`, the `serverTools` prefixes and `betas`, none by default, and the `prices`
  per model, `Price`, whose keys are the models it lets through) and the real key, and exits 2 before it listens on
  bad input or a port in use. `GET /ready` answers 204; on SIGTERM it stops accepting, waits up to 5 seconds and exits
  0. It serves `POST /v1/messages` and `POST /v1/messages/count_tokens` (no query, or `beta=true`) behind the run
  token (`x-api-key` or `Authorization: Bearer`), sends on only `accept`, `anthropic-version` (`2023-06-01` only),
  the checked betas as one `anthropic-beta`, `user-agent` and `x-app`, with `content-type: application/json` and the
  real key as `x-api-key`, follows no redirect, uses no proxy of the environment, and passes the answer through as it
  streams with `content-type`, `request-id`, `retry-after` and `x-should-retry`; an upstream it cannot reach is 502
  `api_error`. It answers 401 without the token, 404 on another endpoint, 413 over 32 MiB, 400 for a body that is not
  a JSON object, and 403 `permission_error`, naming the rule, for a missing or another `anthropic-version`, a model
  without a price, an unlisted beta, a top-level field, message key, role, content block type or block key outside its
  lists (walked at every depth), a tool of a server type the config does not name, a server tool's blocks, a `url` or
  `file` source and a `file_id` in a block or its source; the body it forwards is the one it checked, encoded again.
  One line per request but `GET /ready` on stderr gives the method, path, model and status; a model without a price
  is escaped and cut to 64 characters. The server is behind the new default feature `door` (`axum`, `reqwest` on
  rustls with `aws-lc-rs`); `cicada-agents` keeps the default features off. Covered by `tests/door.rs`.
- `cicada-sandbox`: the door counts what each answer costs and keeps the run to its budget. `DoorFile` gains the
  required `budget` in USD (above 0, read exactly to the nano-dollar; `DoorFile::new` takes it), and each `Price` is
  read exactly to the micro-dollar; more decimal places, a missing, zero or negative budget exit 2. Each answer is
  counted to its end, whether its client stays or not, by its last `usage` (`usage.iterations` summed, a cache write
  not split priced at the 1-hour rate), each counter rounded up to whole nano-dollars: not lower than the bill while
  `serverTools` is empty, an estimate that can be low with server tools. Free: token counting, an upstream it cannot
  reach, a status that is not 2xx and an SSE `error` before `message_start`. Any other failure after the request went
  out is a cut, counted at its `max_tokens` of output (at most the model's `contextTokens`) and its last input, or the
  model's `contextTokens` as 1-hour cache writes when it saw none. A message request without a positive `max_tokens`
  is refused (403). At most 8 requests are under way at once (`PLACES`), token counting included; each takes its place
  before it goes out, and holds it until its answer is counted. Once the cost so far (the answers under way at their
  last input included) reaches the budget, the next message request is refused with 403 `permission_error` "the run's
  budget is spent"; token counting and the answers under way go on. It writes `<out>/usage.json` (`DoorUsage`, format
  1: `requests` per endpoint, `refusals` per rule, per model the tokens, server-tool requests and `costNanoUsd`, the
  total `costNanoUsd` and `budgetExceeded`) empty before it is ready (an `<out>` it cannot write exits 2), after each
  counted answer and refusal, and at the end, through a temporary file and a rename; a later write that fails is
  logged and tried again. On SIGTERM it stops accepting and closes its idle connections, so a new request finds the
  door closed, and a request that waits for a place answers 503 `api_error`; after 5 seconds each answer still under
  way is counted as a cut, and a final write that fails exits 1. `door::serve` takes the output folder and answers the
  final `DoorUsage` or a `ServeError`. The log line of a forwarded request comes at its end, with its tokens and cost,
  and a method or a path the client chose freely is escaped and cut to 64 characters, as the model is. Covered by
  `tests/door.rs` and the unit tests of `door`.

### Changed

- `cicada-app`: the STATE column of `cicada get actors -o wide` writes DEL and the C1 controls of the state's JSON as
  JSON escapes (`\u007f`), so they no longer reach the terminal. Covered by
  `the_state_column_escapes_del_and_the_c1_controls_as_json` (`output.rs`).
- `cicada-sandbox`: the runner's checkout runs git in a cleared environment: an empty `HOME`, the runner's `PATH`, no
  global or system config (`GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1`) and no hooks, its trust of the
  mirror on its command line. An image's system or user git config no longer applies to the checkout: a filter, a Git
  LFS smudge or `core.autocrlf` set there no longer changes the files written into `/work`, and a file stored through
  LFS stays its pointer. The commit is resolved to its full id before the program. This holds for every checkout,
  with or without `changes`.
- `cicada-sandbox`: each problem of a refused `submit_result` is cut at 1 KiB, so a large wrong value cannot make a
  tool result of megabytes; a request line nested deeper than the parser's 128 levels answers `-32700` with the `id`
  that a flat scan finds at its top level, so Claude Code's call does not wait for its timeout. `runner::run`'s rustdoc
  says that it registers its own binary (`std::env::current_exe`) as the `mcp` server.

## 0.36.2 — 2026-12-12

A follow of a container's log on Docker gives its end again when read after it ended, instead of panicking.

### Fixed

- `cicada-containers`: reading the stream of `DockerRuntime::follow_logs` again after it ended panicked
  (`Unfold must not be polled after it returned Poll::Ready(None)`); the stream is now fused, so every read after the
  end gives the end, as `FakeRuntime`'s does. The trait's rustdoc says so for every runtime. The rustdoc of
  `ErrorKind::Conflict` and `ErrorKind::Unsupported` now names `follow_logs`, and that of `FakeRuntime::fail_follows`
  says that a follow whose container already ended keeps its unread lines and its end. The rustdoc of `logs_since`
  and `follow_logs` now says that the order between stdout and stderr is Docker's, which can store a stderr line
  before stdout lines written just before it; the order within each stream holds. Covered by
  `a_follow_gives_the_lines_there_are_then_each_new_one_and_ends_with_the_container` (`fake.rs`) and the steps
  `a_follow_gives_each_line_as_it_is_written_across_a_pause_and_ends` and
  `a_log_driver_none_is_unsupported_created_and_after_it_ran` of `ContainerDockerTest`.

## 0.36.1 — 2026-12-12

Opens of the same new SQLite file at the same moment all succeed. `cicada get tree` prints an actor and everything
under it, with the labels each actor adds to its parent's. The ready-made actors' own timers no longer fill the
outcomes. A container, and an image of the agents' catalog, can name its OCI runtime, such as gVisor's `runsc`.

### Added

- `cicada-app`: `cicada get tree <type/key>` prints the actor and every actor under it, one line per actor with
  box-drawing branches, children in address order, and after each address the labels whose value differs from its
  parent's (all of them on the first line). It walks the existing children route and reads each child for its labels,
  at most 8 at once; the server does not change. `--max` (500 by default) counts the actors read in all: the walk stops
  there, says so on its last line, and still exits 0. `--root` starts at the top of the actor's parents (at most 64
  up), reads the actor's own branch before its siblings so that `--max` does not hide it, and marks it with `◀`. A
  child gone between the listing and its read shows `(gone)`. `-o json` and `-o yaml` give one nested object
  `{address, labels, children}` with every label, `gone`, `given` and `stopped` when true. An absent actor fails with
  exit code 1, as `get actor` does. Covered by the `get_tree_` tests of `tests/cli.rs`.
- `cicada-containers`, `cicada-agents`: a container can run under another OCI runtime than the daemon's default,
  such as gVisor's `runsc`, so an agent with a shell does not share the machine's kernel (ADR 0097).
  `ContainerSpec::runtime` (`None` by default) is passed to Docker as `HostConfig.Runtime`; the public
  `check_runtime_name` takes 1 to 64 characters, a letter or digit first, then letters, digits, `_` or `-` (no `.`),
  and `create` refuses another with `InvalidSpec` before anything is made, on Docker and on the fake. A name the
  daemon does not know fails `create` with Docker's own message as `InvalidSpec`. gVisor's `runsc` must run with
  `--overlay2=none`, or the container's writes stay in its sandbox and `copy_out` finds `/out` empty. The agents'
  catalog takes `runtime` per image (`ImageConfig::runtime`), checked when the catalog is built (a `CatalogError` for
  `images.<name>`), resolved into `ResolvedImage::runtime` and set on the run's container; a spec cannot name one. A
  run whose image names a runtime and whose `end.json` is missing says in its message that the runtime may keep the
  container's writes. `AGENTS_VERSION` goes from 0 to 1, so the agent run and container types' versions rise by one
  and their registrations are replaced in a rolling upgrade, with no host action. No test runs under gVisor. Covered
  by `an_image_under_runsc_runs_its_container_under_runsc` (`crates/cicada-agents/tests/run.rs`),
  `a_malformed_runtime_in_the_catalog_names_the_image` (`catalog.rs`), `a_spec_that_names_a_runtime_fails_to_parse`
  (`spec.rs`), `the_fake_refuses_a_malformed_runtime_and_keeps_a_valid_one` (`crates/cicada-containers/src/fake.rs`)
  and the E2E step `an_unknown_runtime_fails_create_and_a_malformed_one_makes_nothing` of `ContainerDockerTest`.

### Changed

- `cicada-actors`, `cicada-containers`: the ready-made actors' own timers and heartbeats leave no outcome when they end
  `done`. The placement pool's `Check`, each node's `Offer` from `PlacementMember`, the scheduler's `Tick`, the
  node-down monitor's `Poll` and the container actor's `Poll` are sent with `Retention::REMOVE_ON_DONE`; one that ends
  `failed` is listed as before, and so is a `Run`, `Flush`, `Expire` or flow `Continue`. A hidden message answers not
  found to `cicada get message` and `cicada get caused`, so the link up ends for what it caused: a scheduled `Run`
  from its `Tick`, a pool's `Alert` and a grant's `Notify` from a `Check` or an `Offer`, a container's progress, end
  and flow reply from a `Poll`, and a `NodeDown` from the monitor's `Poll`. What they caused stays listed. A redriven
  or retried copy keeps the retention; a timer armed before the upgrade keeps its old one until it fires. No message,
  field or contract changes. Covered by `a_tick_that_ends_done_is_not_listed_and_its_run_is`
  (`crates/cicada-actors/tests/scheduler.rs`), `offers_and_checks_that_end_done_are_not_listed`
  (`placement_member.rs`), `a_poll_that_ends_done_is_not_listed` (`node_down.rs`) and
  `the_polls_that_end_done_are_not_listed_and_the_end_is` (`crates/cicada-containers/tests/actor.rs`).

### Fixed

- `cicada`: when several opens of the same new SQLite file ran at once, in one process or in several (two nodes, or a
  node and an operator command, starting together), one could fail at once with "database is locked" instead of
  waiting `SqliteOptions::busy_timeout`: SQLite answers `PRAGMA journal_mode = WAL` on a fresh file busy without its
  busy wait. `Store::sqlite` now tries the whole open again when any step answers busy, after closing what it opened
  and a pause of 10 to 50 ms, until the busy timeout has passed since the open began; then it fails with
  `StoreError::Unavailable` as before. A try under way may still wait for a lock, so such an open can take longer than
  the busy timeout. Other errors, such as a file of another program or of a newer version, fail at the first try.
  Covered by `opens_of_a_new_file_at_once_all_succeed` (`CICADA_OPEN_RACE_FILES` raises its count),
  `a_busy_try_runs_again_and_none_starts_after_the_timeout`, `an_error_that_is_not_busy_ends_the_tries_at_once` and
  `an_open_of_a_file_locked_past_the_busy_timeout_fails_as_unavailable` in `crates/cicada/src/tests/sqlite/open_race.rs`.
- `cicada-app`: the usage error of the `--label` check of `create actor` and `get actors` (a name given twice, more
  than 16 labels) named `cicada` in its usage line instead of the binary as it was called; it now names the host's
  binary and the subcommand, as clap's own errors do.

## 0.36.0 — 2026-12-12

Cicada runs agents in containers (ADR 0097): the program inside the container, a crate that runs it as a durable flow,
and the image it runs in. Command runs work end to end; runs that need an LLM wait for the sandbox's door.

`cicada-sandbox` gets its binary and its first command, `cicada-sandbox run`: the program inside an agent's container.
It reads `/in/run.json`, checks out a Git commit into `/work`, gives Claude Code a config folder of the run's own, runs
the harness with each event as one capped JSON line on stdout and every stored event whole in `/out/transcript.jsonl`,
kills what the program left, keeps Claude Code's session, checks `/out/result.json` against the run's schema, and
writes `/out/end.json` last, with an exit code per outcome. Claude Code gets the sandbox's built-in tools from
`cicada-sandbox mcp`, a local MCP server: `submit_result` checks the answer against the run's schema at once, so the
agent can fix it in the same run, `report_progress` becomes a `progress` event, and `add_artifact` keeps a file of
`/work` in `/out/artifacts`. An event cut to fit a stdout line says so with `AgentEvent::cut`. A reader now keeps a
known event kind with fields it does not know, and a harness kills what its program left as soon as the program exits.
Nothing changes on the wire of the nodes.

**BREAKING** for Rust code that builds `cicada_sandbox::AgentEvent` with a struct literal of all its fields, as a test
or a host's own harness or sink might: `AgentEvent` gains the public field `cut`. Add `cut: false`, or end the literal
with `..` from another event. Code that reads events, or gets them from `Sequence::stamp`, compiles unchanged.

A new crate, `cicada-agents`, starts the agent run (ADR 0097) with its spec and the check of that spec, before any run
exists: an author writes a `RunSpec` in plain JSON, and the host's `RunPolicy` checks it for its `Author` and resolves
its catalog names. The ready-made policy, `Catalog`, comes from plain config. It also runs: `AgentRun`, a flow under
the host's type name, checks the spec again, takes a permit and a place when the host gives pools, runs the agent
container as its child on no network, and answers once with a `RunEnd`, so command runs work; agent runs that need the
LLM wait for the door. `cicada-agents` is the only library crate that depends on `cicada-containers`, and no other
Cicada crate changes for it.

`images/agent/Dockerfile` builds the image an agent runs in, from the repository or a release tag: `cicada-sandbox` as
a static binary to copy into an image of your own, and a command image and a Claude Code image that run it as process
1 as a user that is not root. No image is published. The E2E suite runs command runs and `claude --version` through
`AgentRun` on real Docker in them.

### Changed

- **BREAKING** `cicada-sandbox`: `AgentEvent` gains `cut: bool`, `"cut": true` on the wire only when set: the runner
  cut the event's long fields to fit a stdout line (`text`; `input` and `output` then hold the start of their JSON
  text as a string), and the event is whole, with the same `seq`, in the run's transcript.
- `cicada-sandbox`: a known kind whose fields do not match this version (a new `role`, `stream` or `of`, a field of
  another type, a missing field) decodes as `EventBody::Unknown` and encodes back as it came, instead of failing, so an
  older reader keeps the events of a newer image. `EventBody::is_stored` is false for an unknown `delta` too. Covered
  by the tests of `src/event.rs`.
- `cicada-sandbox`: a harness kills its program's process group as soon as the program has exited (on Linux before it
  is reaped, so the group's id cannot be reused in between), repeats the kill while the output is still open, and
  reads the output left in the pipes; it drops the prompt's writer when the program exits. A process the program left
  that holds stdout, or holds stdin without reading, no longer keeps the run open. Covered by
  `a_program_that_exits_without_reading_while_a_child_holds_stdin_ends_the_run` and
  `a_child_that_holds_stdout_is_killed_when_the_program_exits` in `src/command.rs`.
- `cicada-sandbox`: the recorded Claude Code streams in `tests/recordings` hold made-up `request_id`s.

### Added

- `cicada-sandbox`: the binary `cicada-sandbox run [--in /in] [--out /out] [--work /work]` (`runner::run` on Unix).
  It refuses, as `badInput` before the program starts, an output folder it cannot write, a `run.json` it cannot read,
  another `format`, a field it does not know, a schema that does not compile (draft 2020-12, nothing loaded from
  outside), and a checkout that fails (`git clone --no-hardlinks` of the read-only mount, then a detached checkout).
  Instructions are `/in/instructions/*.md` in name order and skills `/in/skills/<name>/`. Claude Code runs with
  `--setting-sources user --permission-mode bypassPermissions` and `CLAUDE_CONFIG_DIR` set to a fresh folder holding
  `settings.json` (non-essential traffic off, permission prompts off), `CLAUDE.md` (the instructions, then the import
  `@/work/CLAUDE.md` when the checkout has one) and `skills/`. Each event is one JSON line of at most 15 KiB on stdout
  (`runner::LINE_CAP`), and every event but `delta` is whole in `/out/transcript.jsonl`. Claude Code's session files
  are copied to `/out/session/<session>.jsonl`. `/out/end.json` (`RunnerEnd`: `outcome`, `exitCode`, `reason`,
  `session`, `model`, `usage`, `lastSeq`, `message`) is written last, over anything there; the exit code is 0
  `completed`, 2 `badInput`, 3 `programFailed`, 4 `invalidOutput`, 5 `stopped` or 6 `runnerFailed`; a usage error of
  the command line exits 6 too, with the cause on stderr and no `end.json`. As process 1 of its container the runner
  kills every other process once the program has exited and its stdout and stderr are closed, before it copies the
  session and checks the result, and on SIGTERM sends them SIGTERM and 3 seconds later SIGKILL; otherwise a SIGTERM
  drops the program's run, which kills its group at once. A process that left the program's group (`setsid`) and holds
  its stdout or stderr keeps the run open, as process 1 too, until it closes them or the run is stopped. `RunFile`,
  `HarnessSpec`, `Checkout`, `RunnerEnd` and `Outcome` are public for the node that writes the run's file and reads
  its end. `ClaudeCode` gains `extra_args` and `arg`. `jsonschema` and `tempfile` become dependencies of the crate,
  and `clap` too behind the default feature `cli`, which the binary requires: a library user turns it off with
  `default-features = false`. `nix` gets its `process` feature. Covered by `tests/runner.rs`, which runs the binary through every
  scenario of the change's spec, and the unit tests of `src/runner.rs` and `src/run_file.rs`.
- `scripts/ci/dependency-trees.sh` checks that `cicada-sandbox` has no other Cicada crate in its tree.
- `cicada-sandbox`: the command `cicada-sandbox mcp [--in /in] [--out /out] [--work /work]` (`mcp::Server`), Claude
  Code's local MCP server over stdio, one JSON-RPC 2.0 message per line: `initialize` (the client's protocol version
  when it is `2024-11-05`, `2025-03-26`, `2025-06-18` or `2025-11-25`, else the latest), `ping`, `tools/list` and
  `tools/call`; `-32601` for another method, `-32602` for an unknown tool, `-32700` for a line that is not JSON, and no
  answer to a notification. Its tools touch only the run's own files. `submit_result {result}` lists the run's output
  schema under `result`, without `$schema` and `$id`, with its `$defs` and `definitions` moved to the tool schema's
  root `$defs` (a name taken twice gets `_2`), so every `$ref` to a definition stays `#/$defs/<name>`, and any other
  local `$ref` pointing inside `result` (`#` becomes `#/properties/result`); it checks `result` against the schema of
  `run.json` as it is and
  writes a valid one to `/out/result.json` (through `/out/.result.json.partial`, which the runner removes when one is
  left), the last valid call winning; an invalid one is a tool error naming its first 20 problems, and nothing is
  written. `report_progress {message}` takes 1 to 2,000 characters and answers `ok`. `add_artifact {path, name?}`
  copies a regular file at or below `/work`, symlinks resolved, to `/out/artifacts/<name>`: a name of 1 to 100
  characters of `A-Z a-z 0-9 . _ -`, not `.` or `..`, a file of at most 10 MiB, at most 100 files, and a name used
  again replaces its file; these rules keep an agent tidy and are no security boundary. The runner registers the
  server as `cicada` for Claude Code (`--mcp-config` with a config of its own, and `--strict-mcp-config`, so no other
  server of the image counts), emits a `progress` event of `out` with the message, the call's item and the result's
  parent after each result without an error of `mcp__cicada__report_progress`, and, with an output schema, ends Claude
  Code's `CLAUDE.md` with a line that the answer goes through `submit_result`. The check of a value runs on a thread
  with a 64 MiB stack, shared with the runner's check of the result. `schemars` becomes a dev-dependency. Covered by
  the unit tests of `src/mcp.rs` and by `the_runner_registers_the_server`, `a_progress_report`, `a_refused_report` and
  `a_partial_result_left_behind_is_removed` in `tests/runner.rs`.
- `cicada-agents`: `RunSpec`, camelCase JSON that fails to parse with an unknown field: `harness` (`claudeCode`
  with `model` and `maxTurns`, or `command` with `argv`), `image` and `mounts` as catalog names, `prompt`,
  `instructions` and `inputs` (a file name to its text), `skills` (a skill name to its files), `checkout` (`mount`,
  `commit`), `limits` (`time`, `cpuMillis`, `memoryBytes`, `outputBytes`, each optional) and `outputSchema`. Only
  `harness`, `image` and `prompt` are required. `RunSpec::check` answers the first `Refusal` in a fixed order, its
  `rule` one of `spec.size` (over 256 KiB of JSON), `spec.text` (a NUL character), `spec.depth` (over 32 levels),
  `input.name`, `input.reserved` (`run.json`, `instructions`, `skills`), `instruction.name` (also not `.md`),
  `skill.name`, `skill.path` (a bad path, a file that is a folder of another, or no `SKILL.md`), `harness.argv`
  (empty), `checkout.commit` (not 7 to 64 hex digits), `checkout.mount` (not one of the spec's mounts) and
  `schema.invalid` (does not compile on draft 2020-12, with nothing loaded), and its `message` naming the item.
  Covered by `crates/cicada-agents/tests/spec.rs`.
- `cicada-agents`: the async trait `RunPolicy` (`check(&RunSpec, &Author) -> Result<Resolved, PolicyError>`), with
  `PolicyError::Refused(Refusal)` and `PolicyError::Unavailable`, and the serde types `Author` (`id`, `groups`),
  `Refusal` (`rule`, `message`) and `Resolved`: the image's `reference` and `pull` (`ifMissing`, `never`, `always`),
  the mounts (`name`, `kind` `volume` or `bind`, `source`, `target`, `readOnly` always true), the checkout at its
  mount's target, and `Limits` with every limit set. The rustdoc of `Refusal` lists the ready-made rules.
- `cicada-agents`: `Catalog`, the ready-made `RunPolicy`, from `CatalogConfig` (images, mounts, `limits.default`,
  `limits.max` and `groups.<name>.max`; camelCase, unknown fields refused, readable from TOML). `Catalog::new` fails
  with a `CatalogError` naming the entry for a default or maximum under the floor, a default over the maximum, or a
  mount target that is not absolute and normalised, is `/`, or is, holds or lies in `/in`, `/out`, `/work`, `/tmp` or
  another mount's target. Its check adds `image.unknown`, `mount.unknown`, and `limits.time`, `limits.cpu`,
  `limits.memory` and `limits.output` for a limit over the author's maximum (the largest of their groups' that set
  it, else the catalog's) or under the floor (time and output above 0, `cpuMillis` at least 10, `memoryBytes` at
  least 6 MiB); an unset limit takes the lower of the default and the author's maximum. Images and mounts are open to
  every author. Covered by `crates/cicada-agents/tests/catalog.rs`.
- `cicada-agents`: the run (ADR 0097). A host implements `Runs` (`TYPE`, `CONTAINER_TYPE`, `VERSION` = 1) and builds
  `AgentRuns::<R>::new(policy, runtime, settings, outputs)`, with `with_permits` and `with_placement(pool, needs)` for
  pools; it hosts `flow()`, the flow `AgentRun<R>` (input `RunRequest {spec, author}`, output `RunEnd`), and
  `containers()`, the container job `AgentContainer<R>` with the output store. Both types' version is `R::VERSION` plus
  `AGENTS_VERSION`, 0. The run's steps: `setup` saves the pools and a random container id of 32 hex digits, `check`
  saves the spec's own check and the policy's answer, `permit` and `place` with pools, `start` creates the container as
  the run's child (pinned to the place's node), `end` waits at most the time limit plus 90 minutes (`END_ROOM`), `read`
  reads `/out/end.json` and, with an output schema, `/out/result.json` from the output store (three tries a second
  apart), after its listing, so a file over 64 KiB (`MAX_END_BYTES`, `MAX_RESULT_BYTES`) is never read: such an
  `end.json` is `noEndFile`, such a `result.json` `invalidOutput`; then `remove`, the pools given back, and the answer;
  no retries. The container has the resolved image and pull, no network, each mount read-only (a `bind` source that is
  not absolute is refused), the CPU and memory limits and the time limit as its timeout, all capabilities dropped,
  `no_new_privileges`, 512 processes, no init, inputs `/in/run.json` (`cicada_sandbox::RunFile`),
  `/in/instructions/<name>`, `/in/skills/<skill>/<path>` and `/in/<input>`, outputs `/out` (1000 entries,
  `outputBytes`), and a 35-minute turn. `RunEnd` is flat: `outcome` (`completed`, `refused`, `notStarted`, `timedOut`,
  `invalidOutput`, `failed`, `stopped`), `result`, `refusal`, `code`, `kind`, `reason` (`EndReason`:
  `policyUnavailable`, `pool`, `noEnd`, `noEndFile`, `endMismatch`, `outputs`, `badInput`, `programFailed`,
  `runnerFailed`, `container`), `message`, `logTail`, `usage` (its own `Usage`), `session`, `model`, `outputs` (the
  output store's key) and `lastSeq`. The node checks `result.json` again (at most 64 KiB, no NUL, at most 32 levels,
  valid against the schema), and an `end.json` whose exit code is not the container's is `endMismatch`. A cancelled run
  stops its container, waits for its end as long as the main wait, then removes it and gives the pools back, and ends
  cancelled. The spec's and the policy's types derive `JsonSchema`. `cicada-agents` depends on `cicada-actors`,
  `cicada-containers`, `cicada-sandbox` (without its `cli` feature), `schemars`, `tokio` and `uuid`, and
  `scripts/ci/dependency-trees.sh` lets it have `cicada-containers` in its tree. Covered by
  `crates/cicada-agents/tests/run.rs`, the unit tests of `src/end.rs`, and the contract snapshots `test.agent-run.json`
  and `test.agent-container.json` in `crates/cicada-agents/tests/contracts`.
- The agent image, `images/agent/Dockerfile`, built from the repository root (the root `.dockerignore` serves both it
  and `sample-service/Dockerfile`), with three targets: `sandbox`, `FROM scratch` with only
  `/usr/local/bin/cicada-sandbox`, a static musl binary built on `rust:1.94-alpine` that runs in any Linux image of its
  machine type; `command`, `debian:bookworm-slim` with `git` and `ca-certificates`; and `claude-code`,
  `node:24-bookworm-slim` with `git` and `@anthropic-ai/claude-code@2.1.346`, the version the harness is tested on. Both
  run as the user `agent` (uid 10001, home `/home/agent`), which owns `/work` and `/out`, in `/work`, with the entry
  point `cicada-sandbox run`, so the runner is process 1. A user's own image takes the binary with `COPY
  --from=<the sandbox target's tag>`; the Dockerfile's header shows the build from a release tag. No image is
  published. The E2E class `AgentRunDockerTest` builds the `command` and `claude-code` targets where the suite builds
  its sample image, and runs `AgentRun` with `DockerRuntime` on them: a completed run whose result shows uid 10001,
  process 1 `cicada-sandbox run` and both folders owned by 10001; an invalid result; a cancelled run; and `claude
  --version`. Its containers are named `cicada-rs-e2e-agent-*`, which its hooks and the suite's teardown remove.

## 0.35.0 — 2026-12-12

A container's log can be followed as a stream: `ContainerRuntime::follow_logs` gives each line as it is written, with
the cursor after it, so a live view shows a run's output within a second instead of polling `logs_since`. Nothing
breaks there: the method has a default that fails with `Unsupported`.

A flow run can remove itself a set time after its end, as Kubernetes removes a finished job (ADR 0101). A flow says how
long with `Flow::keep`, the same time for every end; without it a run stays until it is deleted, as before. The time
starts once the caller has its outcome: the run sends itself a `FlowMsg::Remove` due at that turn's time plus the keep
and saves the instant as `removesAt`. The run then goes with its children and their mailboxes, and its watchers get
`Stopped`. A run a flow requested never removes itself: a child goes with its caller, and one created with
`Target::create` stays until it is deleted. Runs that ended before this release stay: delete them, except a run whose
saved `reply` route belongs to a flow (`reply.run` is set), whose caller's cleanup may still send it `Cancel`. The
message and the field change the contract of every flow, so Cicada's base version of flows (`FLOW_VERSION`) goes from 0
to 1 and every flow type replaces its registration in a rolling upgrade, with no change in the host's code. **Every
node runs 0.34 before any node runs 0.35**: a 0.33 node does not check the registered hash in its claims. 0.35 reads
every flow state saved since 0.17.

**BREAKING** for Rust code that builds `FlowState` by all its fields, or matches `FlowMsg` or `FlowState` exhaustively:
add `removes_at: None`, or `..`, and an arm for `FlowMsg::Remove`. Record the contract snapshots of flows again
(`CICADA_UPDATE_CONTRACTS=true`): each shows base version 1.

A new crate, `cicada-sandbox`, starts the agent sandbox (ADR 0097): one event model for what an agent program does,
and a `Harness` trait for the program, so a host can switch the program and keep its transcript. It depends on no Cicada
crate, as the sandbox's binary will run inside the agent's container. It breaks nothing.

### Changed

- **BREAKING** `cicada-actors`: `FlowMsg` gains `Remove` (`{"type":"Remove"}`), and `FlowState` gains
  `removes_at: Option<Timestamp>`, `removesAt` on the wire, written only when set and refused by the typed check on a
  running or cancelling run (ADR 0101). `cicada_actors::flow::FLOW_VERSION` is 1, so the contract of every flow type
  changes and replaces a registration of 0.34 or earlier at a node's start, by the version rule of ADR 0100; the host
  raises nothing. A host or a worker of 0.34 does not know `Remove`: upgrade every node of a flow type before its flow
  gets a keep. A message of 0.17 still in a mailbox at the upgrade fails its turn; a host `Continue` recovers the run.
  Covered by `removes_at_belongs_to_ended_runs_and_round_trips`, `a_flow_has_its_version_and_cicadas_base_version`
  and the contract fixture `tests/contracts/test.sign-up.json` of `cicada-actors`, the snapshots `e2e.flow.json` and
  `flows.onboarding.json` of the sample service, and in `examples/tests/flow_onboarding.rs`
  `an_upgraded_binary_takes_over_a_registration_of_0_17_and_finishes_its_run`, which replaces the test that the
  registration of 0.17 kept a 0.18 binary out, and `an_upgraded_binary_replaces_a_registration_at_base_version_0`.
- `cicada-actors`: the rustdoc of `FlowRun::key`, `FlowRun::start`, `start_in` and `start_child_in` says a key is safe
  to repeat while its run exists: once the run is deleted or removed, the key starts a new run whose step keys repeat
  the old ones.
- `cicada-test`: `version_problem` no longer ends its same-version sentence with "(delete the snapshot to record a new
  type)", which read oddly from the checks of references and fixtures; `check_contracts` still adds it for a snapshot.
  `describe_changes` lists `version 1 -> 2` and `base version 0 -> 1` when they differ, so a raise without a schema
  change no longer shows only the hashes. The check of the ready-made actors' references ends with "If the change is
  meant, rewrite them with `CICADA_UPDATE_CONTRACTS=true`", also right for a changed doc comment.

### Added

- `cicada-containers`: `ContainerRuntime::follow_logs(name, cursor)` returns a `LogFollow`, a boxed `Stream` of
  `FollowedLine`s (the `LogLine` and `next`, the cursor `logs_since` would give after it), from the cursor, then each
  new line, until the container ends or is removed (at once for a created one); call `inspect` after the end. A missing
  container fails the call with `Conflict`, a log that can never be read gives `Unsupported` as the first item, and a
  read error is the last item. The default fails with `Unsupported`, so a host's own runtime compiles unchanged.
  `DockerRuntime` follows Docker's log without bollard's request timeout. `FakeRuntime` streams its log and each
  `push_log` until the container ends, with `Method::FollowLogs`, `Call::FollowLogs` and `fail_follows(name, kind)`,
  which breaks the open follows of a container. `futures-core` becomes a dependency of the crate. Covered by the
  fake's follow tests in `src/fake.rs` and the follow scenarios of the E2E class `ContainerDockerTest`.
- `cicada-actors`: `Flow::keep(&self) -> Option<Duration>`, `None` by default (ADR 0101). With a keep, the turn that
  sends the outcome to an actor route, or the turn that ends a run without a route, done, cancelled or failed, sends the
  run `FlowMsg::Remove` due at the turn's time plus the keep, with the flow's retry policy, and saves that instant as
  `removes_at`. A run whose route is a flow's (`Step::request_flow`) arms nothing: its caller's cleanup may still send
  it `Cancel`; a child goes with its caller, and one created with `Target::create` stays until it is deleted. A keep
  that would end after `MAX_INSTANT` arms nothing, and a `Continue` never arms a removal. `Remove` stops the run
  (`Turn::stop`) with its descendants and their mailboxes, without their cleanup, only when `removes_at` is set and due;
  otherwise it writes nothing. The saved instant decides, also when the keep changes later, and a lost `Remove` (purged,
  or failed for good) leaves the run until it is deleted. Covered by `crates/cicada-actors/tests/flow_keep.rs`.
- `cicada-sandbox`: `AgentEvent`, one JSON object per event with `seq`, `time` (RFC 3339 in UTC with milliseconds),
  `item` and `parent` when set, and a `kind` with its fields (`EventBody`): `started`, `message`, `thought`,
  `toolCall`, `toolResult`, `progress`, `usage` (the run's totals so far, `costUsd` only when the program reports a
  cost), `delta` (live only: `EventBody::is_stored` is false for it) and `ended`. A kind it does not know decodes as
  `EventBody::Unknown` and encodes back as it came. A harness emits `Draft`s to an `EventSink`; `Sequence` stamps them
  with `seq` from 1 and the time, and `Recorder` keeps them in memory for tests.
- `cicada-sandbox`: the `Harness` trait (`name`, `run(&RunContext, &mut dyn EventSink) -> Result<HarnessEnd,
  HarnessError>`): `started` once the program runs and `ended` last, the prompt on stdin, the program killed on a
  failed emit or when the run is dropped. `Command` runs an argv and reports its output lines as `progress` and its
  exit code in `ended`. `ClaudeCode` runs `claude -p --output-format stream-json --verbose --include-partial-messages`
  (with `--model` and `--max-turns` when set) and maps its stream with `ClaudeCodeParser`: assistant blocks to
  `message`, `thought` and `toolCall`, tool results to `toolResult`, text and thinking deltas to `delta`, the result to
  `usage`, and the session, model and result subtype into `ended`. Covered by the crate's unit tests and by
  `tests/claude_code.rs`, which plays streams recorded with Claude Code 2.1.346.
- `cicada-sandbox`: on Unix a harness runs its program in a process group of its own and kills the whole group when
  the run ends, fails or is dropped, so a process the program started, in the background too, does not outlive the
  run; one that starts a session of its own leaves the group. The harness finishes writing the prompt and closes
  stdin before it waits for the program. Signals go through `nix` 0.31 (Unix only). Covered by the tests of
  `src/command.rs`.

## 0.34.0 — 2026-12-12

Actors get labels: name and value pairs set at the create and fixed for the actor's life, so a key only has to
identify its actor and the labels say what it is about (ADR 0098). A child has its parent's labels and its own. A create
takes them in a turn, from `ActorSystem`, a flow's `Target`, `PUT /actors/{type}/{key}`, a worker's report and
`cicada create actor --label`; the actor views show them. The actor listings filter by labels, across types: an
`ActorFilter` in Rust, `label=name=value` over HTTP and `cicada get actors --label`. Both SQL stores gain the additive
migrations 11 and 12. `ActorAddress::child_key` gives a child a short, stable key from its parent's address and a
name (ADR 0099).

A type gets a version (ADR 0100): `Actor::VERSION`, 1 unless it says otherwise. A node with a higher version replaces
the registered contract at its start, and from then on only executors with the registered contract claim the type's
turns, so a contract changes with a rolling upgrade instead of a stop of every node. A start checks every type before
it registers any. Both SQL stores gain the additive migration 13. **Every node runs 0.34 before any type raises its
version**: a 0.33 node does not check the registered hash in its claims. The contract snapshots of `cicada-test` ask
for a raised version when a contract changed, so the mistake shows in a test run instead of at a deploy, and flows and
container jobs get a `VERSION` of the host's next to the base version of Cicada's part.

**BREAKING** for Rust code that builds `CreateOptions` with a struct literal (use `CreateOptions::new()` and its
builders), or builds `ActorRecord`, `ActorSnapshot`, `ActorView`, `ActorCreate`, `CreateActorRequest` or
`ActorCreateView` by all their fields, or matches them by every field: add `labels: Default::default()`, or `..`. A
call of `list_actors` or `list_actors_with_state` with a prefix of another type than `&str`, `&String` or `String`
adds `.as_str()` or `&*`. Upgrade every server before a client filters by labels. A struct literal of `TypeDef`,
`TypeView` or `RegisterTypeRequest` adds the versions, and an exhaustive match of `RegisterContractResult` adds
`Replaced`.

### Changed

- **BREAKING** `cicada`: `CreateOptions` is `#[non_exhaustive]` and gains `labels: BTreeMap<String, String>` and
  `label(name, value)`; build it with `CreateOptions::new()` and its builders. `ActorRecord`, `ActorSnapshot` and
  `ActorView` gain `labels: BTreeMap<String, String>` after `pinned_to`, and `ActorCreate` (the commit's create, which
  hosts build for `ActorSystem::complete_turn`), `CreateActorRequest` and `ActorCreateView` gain the create's own
  `labels` (ADR 0098); a struct literal adds `labels: Default::default()`, and a pattern that names every field adds
  `..`. Migration 11 of SQLite and PostgreSQL adds `actors.labels` (`TEXT NOT NULL DEFAULT '{}'`, `jsonb` on
  PostgreSQL), with no index; every existing actor has none. It is additive: nodes of schema 10 keep running, but they
  create actors without labels, so a child they create inherits none, and a restart of an actor in one commit by such a
  node on PostgreSQL keeps the old life's labels; a schema-10 binary refuses the migrated store. Start the new nodes
  before stopping the old ones, and upgrade servers before clients and workers that send labels: an older server
  answers a `PUT` with labels with `400` and refuses a report whose creates carry them.
- **BREAKING** `cicada`, `cicada-client`: `ActorSystem::list_actors` and `list_actors_with_state`, and
  `ActorClient::list_actors` and `list_actors_with_state`, take `filter: impl Into<ActorFilter>` where they took
  `prefix: &str`. A `&str`, `&String` or `String` converts, so `list_actors("runs.", None, 100)` still compiles; a
  call with another type that derefs to `str` (`&Arc<str>`, `&Box<str>`), or with `p.as_ref()` in generic code, adds
  `.as_str()` or `&*`. Migration 12 adds the GIN index `actors_labels` on `actors.labels` on PostgreSQL, and is empty
  on SQLite, which filters without an index. It is additive: nodes of schema 11 keep running and never use the index;
  a schema-11 binary refuses the migrated store. On PostgreSQL the index is built inside the migration's transaction,
  not `CONCURRENTLY`, so it holds writes to `actors` while it builds, one pass over the table. Upgrade every server
  before a client filters by labels: an older server ignores `label` and lists every actor under the prefix, which the
  client then refuses (see Added).
- `cicada-app`: `cicada create actor --label` refuses a name given twice or more than 16 labels (exit 2), and checks a
  value against `MAX_LABEL_VALUE_LENGTH` of the core. Covered by
  `a_label_name_given_twice_or_too_many_labels_are_usage_errors_for_both_commands` in `crates/cicada-app/src/cli.rs`.

- **BREAKING** `cicada`: a version per type (ADR 0100). `TypeDef` gains `version` and `base_version`,
  `RegisterContractResult` gains `Replaced { registered, previous }` and its `Conflict` gains `reason`, `TypeView`
  gains `version` and `base_version`, and `RegisterTypeRequest` gains `version` and `base_version` (both
  `Option<u32>`); a struct literal adds them, a pattern that names every field adds `..`, and an exhaustive match adds
  `Replaced`. `cicada::testing::claim_and_abandon` claims with the registered contract of each type. A start now
  reads the registry (a worker over HTTP: `GET /types`) once more, before it registers. Migration 13 of SQLite and PostgreSQL adds
  `actor_types.version` (`DEFAULT 1`) and `actor_types.base_version` (`DEFAULT 0`). It is additive: a node of schema
  12 keeps running, registers and claims as before, and cannot open the migrated store. **Every node runs 0.34 before
  any type raises its version**: a 0.33 node does not check the registered hash in its claims, so it would keep
  claiming a replaced type. Going back to a lower version after a higher one ran is refused at the start.
- `cicada-test`: `check_contracts` and `assert_contracts_match` compare a changed contract with its snapshot by version
  and base version, through the new `version_problem` (see Added). A change that raised neither number, or lowered
  one, fails also with `CICADA_UPDATE_CONTRACTS=true` and writes nothing: `snap: the contract changed and its version
  did not; raise VERSION to 2, or give the type a new name (delete the snapshot to record a new type)`. A raise fails
  without update mode, asking to record it, and update mode records it. So update mode **no longer records a changed
  contract at the same version**: raise `VERSION` first. A snapshot without version fields reads as version 1 and base
  version 0, so existing snapshots stay valid. The checks of the ready-made actors' references in
  `docs/reference/contracts` and of the test flow's and the container job's fixtures follow the same rule. Covered by
  the version tests in `crates/cicada-test/tests/snapshots.rs`,
  `a_changed_reference_at_the_same_version_fails_with_update_and_stays` in `crates/cicada-actors/tests/wire_formats.rs`
  and `a_container_job_has_its_version_and_cicadas_base_version` in `crates/cicada-containers/tests/actor.rs`.
- `cicada`: the rustdoc of `CONTRACT_CONFLICT` says that the version rule refused a replace and that the detail names
  the rule, and the schema of `TypeView.version` has the minimum 1 (`docs/openapi.json`).

### Added

- `cicada`: labels on an actor (ADR 0098). `CreateOptions::label(name, value)` on every create: `Turn::create_with`,
  `create_child_with`, `create_raw_with`, `create_child_raw_with`, `ActorSystem::create_with` and
  `create_actor_with`. A name matches `[a-z][a-z0-9._-]*`, at most 100 characters; a value has 1 to 100 characters and
  no control character; an actor has at most 16, its parent's included. Beyond those bounds the call fails:
  `TurnError::Invalid` in a turn, `OpError::Invalid` (`400` over HTTP) outside one, `StoreError::Invalid` for a commit
  or report that carries them. A child create, typed or raw, local or in a worker's report, gets the committing
  actor's stored labels and its own, its own value winning; more than 16 after that merge makes the commit `Rejected`,
  whether the child exists or not. An independent create inherits nothing. An actor that exists keeps its labels, as it
  keeps its pin; two creates of one address in one turn with other labels are `TurnError::Invalid` at the second call.
  A delete and create, and a restart in one commit, start a new life with the new create's labels. Names that start
  with `cicada.` are for Cicada's own actors; nothing checks it. `ActorSystem::get_actor`, `list_actors_with_state`
  and the views carry them. Covered by `labels_are_checked_against_their_bounds` in `runtime/limits.rs`, the
  conformance module `labels.rs` (every backend), the labels in
  `control_a_restart_of_an_actor_that_is_there_starts_a_new_life_in_every_field` and in the fuzz comparison,
  `a_database_of_schema_version_10_is_opened_and_its_actors_have_no_labels` (SQLite and PostgreSQL), and the runtime
  tests in `crates/cicada/src/tests/runtime/labels.rs`.
- `cicada`: on the wire, `labels` is a JSON object of name to value: optional on `PUT /actors/{type}/{key}` and on a
  report's `ActorCreateView`, where absent, `null` and `{}` mean none and an empty map is left out, so the bytes of a
  create without labels are unchanged; always written on `ActorView`, `{}` for none, and a view of an older server
  without it reads as none. `fixtures/leases.json` gains `complete-request-returned-labelled-create`, the accepted
  `complete-request-create-labels-empty` and `-null`, and four invalid label cases. Covered by
  `labels_are_optional_on_a_create_and_always_on_a_view` in `crates/cicada/src/api/tests.rs`,
  `a_returned_create_carries_its_labels_and_bad_labels_fail_conversion` in `crates/cicada/src/api/leases/tests.rs`
  and `crates/cicada/tests/fixtures.rs`. `docs/openapi.json` has the fields.
- `cicada-axum`, `cicada-client`: `PUT /actors/{type}/{key}` takes `labels` and `ActorClient::create_actor_with` and
  `HttpActorApi::create_actor_with` send them. Covered by
  `put_takes_labels_get_shows_them_and_a_child_created_over_http_inherits` in `crates/cicada-axum/tests/api.rs`,
  `a_labelled_create_is_read_back_and_bad_labels_are_bad_requests` in `crates/cicada-client/tests/client.rs` and
  `create_send_and_watch_answer_as_on_the_store` in `crates/cicada-client/tests/actor_api.rs`.
- `cicada-actors`: `Target::label(name, value)`, chained after `Target::create` or `Target::child` like `pinned_to`. A
  label on a target the send does not create fails the turn for good; labels are not saved in the journal. Covered by
  `a_labelled_send_creates_its_target_with_labels_and_a_label_without_a_create_fails` in
  `crates/cicada-actors/tests/flow.rs`.
- `cicada-app`: `cicada create actor --label name=value`, repeated, split at the first `=`; a bad label is a usage
  error (exit 2). `describe actor` and `get actor -o json|yaml` show `labels`; the tables leave them out. Covered by
  `labels_of_a_create_repeat_and_split_at_the_first_equals_sign` in `crates/cicada-app/src/cli.rs` and
  `an_actor_created_with_labels_shows_them_and_a_bad_label_is_a_usage_error` in `crates/cicada-app/tests/cli.rs`.
  `docs/reference/cli.md` has the option.
- `cicada`: the actor listings filter by labels. `cicada::ActorFilter` (at the crate root) has `new()`,
  `prefix(..)`, `label(name, value)` (a name given again replaces its value) and the public fields `prefix` and
  `labels`; an actor is listed when its address starts with the prefix and it has every label with that value, across
  types, with the order, cursors and limit of a listing without labels. `ActorSystem::list_actors` and
  `list_actors_with_state` refuse a label beyond the bounds of a label, or more than 16, with `OpError::Invalid`.
  PostgreSQL tests the labels with `labels @> $n::jsonb` through the index of migration 12; SQLite tests each with
  `json_extract` and scans the prefix range, the whole table on every page when there is no prefix. Covered by the
  conformance module `label_filter.rs` (every backend),
  `a_database_of_schema_version_11_is_opened_and_its_actors_are_listed_by_labels` (SQLite and PostgreSQL), and
  `both_listings_filter_by_labels_and_still_take_a_prefix` and
  `a_listing_refuses_a_filter_beyond_the_bounds_of_a_label` in `crates/cicada/src/tests/runtime/labels.rs`.
- `cicada-axum`: `GET /actors` and `GET /actors/states` take `label=name=value`, repeated, split at the first `=`; one
  without `=`, a bad name or value, a name twice or more than 16 is `400`. With a `label`, the answer has the header
  `Cicada-Label-Filter: applied` (`cicada::api::LABEL_FILTER_HEADER` and `LABEL_FILTER_APPLIED`). `docs/openapi.json`
  has the parameter and the header. Covered by
  `both_listings_filter_by_labels_refuse_a_malformed_filter_and_say_they_applied_it` in
  `crates/cicada-axum/tests/api.rs` and `both_routers_describe_the_label_filter_and_its_header_on_both_listings` in
  `crates/cicada-axum/tests/openapi.rs`.
- `cicada-client`: the listings send each label as `label=name=value`, percent-encoded; with labels, a `200` without
  `Cicada-Label-Filter: applied` is a `ClientError::Body` that says the server ignored the label filter, so a server
  before 0.34.0 never yields an unfiltered list. Covered by
  `both_listings_send_a_label_filter_and_the_server_refuses_a_bad_one` and `a_filtered_listing_fails_when_the_server_did_not_apply_the_filter_and_one_without_labels_does_not` in
  `crates/cicada-client/tests/client.rs`.
- `cicada-app`: `cicada get actors --label name=value`, repeated; a bad one or a name twice is a usage error (exit 2),
  and a server that ignored the filter makes the command fail (exit 1). Covered by
  `labels_of_a_listing_repeat_and_split_at_the_first_equals_sign` in `crates/cicada-app/src/cli.rs`, and
  `get_actors_lists_only_the_actors_with_every_label` and
  `get_actors_with_a_label_fails_against_a_server_that_ignores_the_filter` in `crates/cicada-app/tests/cli.rs`.
  `docs/reference/cli.md` has the option.
- `cicada`: `ActorAddress::child_key(name)`, a short, stable key for a child from its parent's address and a name the
  parent chooses (ADR 0099): the first 60 bits of SHA-256 over the canonical address, one `0x00` byte and the name,
  as 12 characters of lower-case base32 (`a-z2-7`). The same address and name give the same key on every node and
  after a restart, so a turn that runs again reaches the same child; the rule never changes. Two children of one type
  collide with a chance of about n²/2⁶¹. `fixtures/canonical.json` gains the list `childKeys` for other
  implementations. Covered by `a_child_key_is_twelve_base32_characters_and_the_same_for_the_same_input` and
  `a_ref_with_one_string_field_takes_a_child_key_unchanged` in `crates/cicada/src/address/mod.rs`, and
  `every_child_key_case_gives_its_key_from_its_canonical_address_and_child_name` in `crates/cicada/tests/fixtures.rs`.
- `cicada`: a version per type (ADR 0100). `Actor::VERSION` (1 to 2³¹−1, default 1) and `Actor::BASE_VERSION` (0 to
  2³¹−1, default 0, the version of what Cicada writes into a type, such as a flow's journal; a host leaves it), and
  `Contract::version`, `base_version` and `versioned(version, base_version)`. A contract's JSON form holds `version`
  when it is not 1 and `baseVersion` when it is not 0, and the hash is taken over that form, so every existing hash
  stays. A registration with another hash replaces the registered one when neither number is lower and one is higher;
  any other is a conflict whose reason names the rule (a lower version, a lower base version, or another contract at
  the same versions: raise `VERSION`, or give the type a new name). The rule and the replace are one atomic step: of
  two concurrent replaces the higher numbers end registered. A node's or a worker's start reads the registry and
  checks every hosted type before it registers any, so one conflict registers nothing; a replace is logged at info. A
  version out of bounds fails the start. A claim, by a node or through `lease_turns`, admits an actor only when the
  claimer's hash for its type is the registered one, checked in the claim's statement on every backend, and
  `next_due_at` leaves such actors out, so an older node finishes its running turn, claims nothing more of the type
  without spinning, and goes on with its other types. Covered by the conformance module `type_versions.rs` (every
  backend), the tests in `crates/cicada/src/tests/runtime/type_versions.rs`,
  `a_newer_version_replaces_the_registration_and_names_the_previous_one` in `crates/cicada/tests/registration.rs`,
  `registering_again_compares_the_contract_hash_then_the_versions` in `crates/cicada/src/store/support.rs`, the
  version tests in `crates/cicada/src/contract.rs`, the replace answers in the fuzz comparison of the backends, and
  `a_database_of_schema_version_12_is_opened_and_its_types_are_at_version_1` (SQLite and PostgreSQL).
  `fixtures/contracts.json` gains `default-versions-stated`, `version`, `base-version` and
  `version-and-base-version`; every existing case keeps its hash.
- `cicada-axum`, `cicada-client`, `cicada-app`: `PUT /types/{name}` takes optional `version` and `baseVersion`
  (absent: 1 and 0; out of bounds: `400`), answers `200` with the new type for a replace and `409 contract-conflict`
  with the rule in its detail for a conflict; `GET /types` and `GET /types/{name}` always write `version` and
  `baseVersion`, and a view of an older server reads as 1 and 0. `ActorClient::register_type` sends the versions only
  when they are not 1 and 0, so a contract at the defaults still registers on a 0.33 server. `cicada get types` has a
  `VERSION` column (`2`, or `2+1` with a base version). The referee of `cicada-conformance` takes the versions on its
  `PUT /types`. Covered by `a_newer_version_registered_over_http_replaces_the_type_and_an_older_one_is_a_409` in
  `crates/cicada-axum/tests/api.rs`, `versions_are_optional_on_a_registration_and_always_on_a_type_view` in
  `crates/cicada/src/api/tests.rs`, `a_higher_version_is_sent_and_replaces_the_type_and_the_defaults_are_left_out` in
  `crates/cicada-client/tests/client.rs` and `a_type_shows_its_version_and_its_base_version_when_it_has_one` in
  `crates/cicada-app/src/output.rs`. `docs/openapi.json` has the fields.
- `cicada-test`: `version_problem(old, new)`, the version rule of ADR 0100 as a sentence: what is wrong with a change
  from a recorded contract to a new one of the same type (the same versions with another hash, or a lower version or
  base version, naming both pairs), or `None` for an equal hash or a raise.
- `cicada-actors`, `cicada-containers`: `Flow::VERSION` and `ContainerJob::VERSION` (default 1), the host's version of
  a flow or a container job type, and `cicada_actors::flow::FLOW_VERSION` and `cicada_containers::CONTAINER_VERSION`
  (both 0), the version of Cicada's part of their contracts (the messages, and the state besides the host's input,
  output or request), set as each type's base version. Cicada raises its number when its part changes, so a host never
  raises its own for a change of Cicada's. Every flow and container job keeps its hash. Covered by
  `a_flow_has_its_version_and_cicadas_base_version` and the hash of `the_contract_of_a_test_flow_matches_its_fixture`
  in `crates/cicada-actors/tests/wire_formats.rs`, and `a_container_job_has_its_version_and_cicadas_base_version` in
  `crates/cicada-containers/tests/actor.rs`.

## 0.33.3 — 2026-12-09

Fewer requests and an expiry for `ObjectOutputStore`: a value remembers each log's end on its node, so the log
archiver's idle round costs 2 requests and no list instead of 4 with 2 lists, and `expire` with `with_retention_days`
removes old containers as `FolderOutputStore::expire` does. The layout of ADR 0095 is unchanged, so 0.33.2 and 0.33.3
nodes can share a prefix.

### Added

- `cicada-containers`: `ObjectOutputStore` remembers in memory, per value and its clones and for up to 1024 containers
  (the one used longest ago goes first), the end of each log that a call learned after reading the generation. An
  `append_logs` after the remembered cursor creates the next page without listing: 3 requests instead of 6. `log_end`
  reads the generation and makes a `head` of the remembered next page: 2 requests while it is absent, and a listing (5
  in all) when another value appended. A stale end only ever gives `Conflict`, which stores nothing; a collision, a
  restart, an error other than a `Conflict` found by a listing, a generation gone or changed, `remove` and `expire`
  drop the entry, and such a `Conflict` keeps the end the listing learned. A new value, as after a
  restart of the node, starts cold at the old costs, so give one value to the archiver and the container actors of a
  node. An archiver round with new lines costs 5 requests instead of 10, and one of a new value 7. Covered by
  `each_call_makes_the_requests_of_the_table`, `two_values_as_two_nodes_keep_each_line_once`,
  `a_remove_by_another_value_makes_a_remembered_append_a_conflict_that_writes_nothing`,
  `a_generation_changed_during_a_remembered_append_lists_and_conflicts`,
  `more_containers_than_the_bound_drop_the_one_used_longest_ago`,
  `archiver_rounds_cost_fewer_requests_with_a_remembered_end` and
  `two_archivers_with_two_values_store_every_line_once` in `crates/cicada-containers/src/outputs/objects/tests.rs`.
- `cicada-containers`: `ObjectOutputStore::with_retention_days(NonZeroU32)` and `ObjectOutputStore::expire()`, with
  the meaning of `FolderOutputStore::expire`: it removes, as `remove` does, each container under
  `<prefix>/containers/` with a name the store makes whose newest object, by the `last_modified` the object store
  lists, is at least that many days old, and gives how many it removed; without a retention it gives 0 and makes no
  request. It reads no object: one list of `<prefix>/containers/` per run (a request per 1000 objects), and per old
  container a second list just before its removal, which keeps a container written meanwhile and skips, uncounted, one
  already gone; then 3 requests and the deletes. It tries every container and fails with the first error, which names
  the container by its safe name, never a key, the prefix or a host path. There is no lock: a write that lands between
  the second list and the removal is lost, so choose days longer than the longest quiet run, and run it on one node per
  prefix or at a longer period. Covered by `expire_removes_containers_past_the_retention`,
  `expire_keeps_a_long_live_log`,
  `expire_removes_a_container_of_dead_objects_and_leaves_what_is_not_a_container`,
  `expire_keeps_a_container_written_before_its_second_look_and_skips_one_removed` and
  `a_failed_removal_lets_expire_remove_the_rest_and_names_no_key` in the same file.

### Changed

- E2E (tests only): the S3 part of `ObjectStoreDockerTest` runs against RustFS (`rustfs/rustfs:1.0.4`, pinned by
  digest) instead of `bitnamilegacy/minio`, whose upstream is archived and publishes no images. The class makes up the
  access key and secret and creates the bucket with a `PUT` signed by `AmazonS3::signed_url`; every step is unchanged.

## 0.33.2 — 2026-12-09

Container outputs on a shared object store: `ObjectOutputStore`, behind the new feature `objects` of
`cicada-containers`, keeps a container's log and output files on a host's `object_store` so that every node reads them,
on S3 with `objects-aws` and on Azure Blob with `objects-azure`; `check_create_only` lets a host find at start a store
that would lose the guard of `append_logs`.

### Added

- `cicada-containers`: the feature `objects` with `ObjectOutputStore::new(store, prefix)`, an `OutputStore` on a host's
  `Arc<dyn object_store::ObjectStore>` under a prefix, and the re-export `cicada_containers::object_store` (0.14.2, with
  `LocalFileSystem` and `InMemory`). The host builds the object store, so Cicada holds no
  credential. The layout of ADR 0095 needs only `PutMode::Create` and `PutMode::Overwrite`: one object per log page,
  created only if absent under a key that the page before fixes, so two writers after one cursor give one `Ok` and one
  `Conflict`, also on two nodes, and a `Conflict` stores nothing; a `gen` object whose delete makes `remove` one write,
  the old objects deleted after; files under the SHA-256 of their path with a header line of path and mode, so names
  and paths that differ by case stay apart on a case-insensitive disk. A backend without `PutMode::Create` fails appends
  and first writes with `Other`; only a transient I/O error is `Unavailable`. There is no `expire`: outputs stay until
  `remove`. `log_end` costs 4 requests and `append_logs` 6. Covered by
  `it_passes_the_check_twice_in_memory_under_a_prefix_beside_other_data`,
  `it_passes_the_check_on_the_local_file_system`, `eight_appends_after_one_cursor_store_one_page`,
  `an_append_that_overlaps_a_remove_runs_again_and_conflicts`, `a_retried_write_that_landed_counts_as_stored`,
  `names_and_paths_that_differ_by_case_stay_apart_on_the_local_file_system`, `errors_map_by_cause` and
  `each_call_makes_the_requests_of_the_table` in `crates/cicada-containers/src/outputs/objects/tests.rs`.
- `cicada-containers`: the features `objects-aws` and `objects-azure`, which turn on `object_store`'s S3 and Azure Blob
  backends on the rustls and aws-lc-rs the workspace already builds (no native-tls or OpenSSL). With either, a failure
  whose cause holds an `object_store::client::HttpError` of kind `Connect`, `Request`, `Timeout` or `Interrupted` is
  `Unavailable`; a 401, a 403 and an HTTP status left after `object_store`'s own retries stay `Other`. With no
  credential off the cloud, S3 tries instance metadata and Azure a managed identity, so a call fails with `Unavailable`
  only after about 3 minutes of retries. Covered by `an_http_error_maps_by_its_kind`,
  `no_server_behind_an_s3_store_is_unavailable`, `no_server_behind_an_azure_store_is_unavailable` and
  `s3_without_conditional_writes_fails_with_other_before_any_request`.
- `cicada-containers`: `ObjectOutputStore::check_create_only` (ADR 0096), which a host calls once at start: it creates
  one object under `<prefix>/probes/` twice with `PutMode::Create` and deletes it in any case, 3 requests, and fails
  with `Other` when the second create succeeds or `Create` is refused, so an S3-compatible store that ignores
  `If-None-Match` is found before it loses lines. The store never calls it on its own. Covered by the
  `check_create_only_*` tests in `crates/cicada-containers/src/outputs/objects/tests.rs`.
- E2E: the class `ObjectStoreDockerTest`, eleventh, runs `ObjectOutputStore` against MinIO
  (`bitnamilegacy/minio:2025.7.23-debian-12-r5`) and Azurite (`mcr.microsoft.com/azure-storage/azurite:3.38.0`), both
  pinned by digest, with credentials it makes up: `check_output_store` under two prefixes, eight stores with their own
  clients racing after one cursor (one `Ok`, seven `Conflict`, every line once), `check_create_only`, `remove`, a wrong
  secret (`Other`) and a file header over 4 KiB (a ranged read with `If-Match`). The suite now also pulls from MCR.

## 0.33.1 — 2026-12-08

Every token of the command line is trimmed and a blank one counts as none, and a blank `CICADA_SERVER` or
`CICADA_CONTEXT` counts as unset for every command, as it already did for `worker`; the rustdoc of `get_actor`
names what its snapshot holds.

### Changed

- `cicada`, `cicada-actors`: rustdoc only, no behaviour or API change. The rustdoc of `ActorSystem::get_actor` says what
  the `ActorSnapshot` it returns holds, `last_turn_at` included, and that an absent instance is `None`; two doc comments
  are rewrapped, and two redundant link targets in the rustdoc of `Sends` are dropped.

### Fixed

- `cicada-app`: a token from `--token`, `CICADA_TOKEN`, the chosen context or a host command's `default_token` is
  trimmed, and one that is blank after trimming counts as none, so the next source applies: the flag, then the variable,
  then the context, then the host's `default_token`. This holds for the operator commands, host commands and the worker
  over HTTP. Before, `CICADA_TOKEN="  "` sent `Authorization: Bearer   ` and hid the context's token and the host's
  default token, and a token with whitespace at an end (the `\r` that `$(cat file)` keeps from a file with CRLF line
  ends, or the newline of `default_token(fs::read_to_string(file)?)`) failed with "invalid token". A bearer token never
  holds whitespace, so no valid token changes. `config set-context` stores the token of `--token` trimmed, and none when
  it is blank. A blank `CICADA_SERVER` or `CICADA_CONTEXT` counts as unset for the operator and host commands too; a
  non-blank one, and the flags `--server` and `--context`, are used as given. The worker's check of its mode is
  unchanged: `worker --store --token ""` is still refused. Upgrade: a script that set `CICADA_TOKEN="  "` while a
  context or the host gives a token now sends that token. Covered by
  `a_token_is_trimmed_and_a_blank_one_counts_as_none`,
  `a_blank_server_or_context_variable_counts_as_unset_but_a_flag_is_used_as_given` and
  `the_host_s_default_token_comes_after_the_flag_the_variable_and_the_context` in `crates/cicada-app/src/config.rs`, and
  `a_blank_token_is_stored_as_none_and_a_blank_variable_gives_way_to_the_context` in `crates/cicada-app/tests/cli.rs`.

## 0.33.0 — 2026-12-08

An actor keeps the time of its last turn: `get_actor`, `list_actors_with_state`, `GET /actors/{type}/{key}` and
`GET /actors/states` serve it as `lastTurnAt`, so a dashboard reads it for every actor in one page instead of reading
outcomes, and both SQL stores gain an additive migration 10; a flow cleanup's `give_back` of an id that is no take
of a pool fails for good, also after a release of that id.

**BREAKING** for Rust code that builds `ActorRecord`, `ActorSnapshot` or `ActorView` by all their fields, or matches
them by every field: add `last_turn_at: None`, or `..`.

### Changed

- **BREAKING** `cicada`: `ActorRecord`, `ActorSnapshot` and `ActorView` gain `last_turn_at: Option<Timestamp>` (ADR
  0094); a struct literal adds `last_turn_at: None`, and a pattern that names every field adds `..`. Migration 10 of
  SQLite and PostgreSQL adds the nullable column `actors.last_turn_at`, with no backfill and no index. It is additive:
  nodes of schema 9 keep running, but their turns leave the time as it was and a restart of an actor in one commit by
  such a node on PostgreSQL keeps the old life's time; a schema-9 binary refuses the migrated store. Start the new
  nodes before stopping the old ones.

### Added

- `cicada`: the time of an actor's last turn (ADR 0094). Every committed commit of the actor's own turn sets it to the
  commit's store time, the `finishedAt` of the outcome it writes: done, failed, cancelled and rescheduled, a
  claim-limit failure included (which runs no handler), from a node or through `POST /leases/complete`. A claim, a
  renewal, a release, a lost claim, a fenced or rejected commit, a cancel of a pending message, a purge, a pause or a
  resume from outside or by another actor, and another actor's turn leave it; a turn that pauses, resumes or purges its
  own actor commits, so it counts. A new actor, and a new life of an address, also one a commit deletes and creates,
  has none, and so has every existing actor until its next turn. On the wire it is `lastTurnAt`, the last field of
  `ActorView`, always written and `null` for none; a view of an older server without it reads as none, the same as an
  actor without a turn. `GET /actors` stays address-only, and no change hint is added, so a view kept up by change
  hints can show an older time. Covered by the conformance module `last_turn.rs` (every backend), the field in
  `control_a_restart_of_an_actor_that_is_there_starts_a_new_life_in_every_field` and in the fuzz comparison,
  `a_database_of_schema_version_9_is_opened_and_its_actors_have_no_last_turn` (SQLite and PostgreSQL),
  `get_actor_and_list_actors_with_state_carry_the_time_of_a_local_turn` and
  `a_complete_turn_sets_the_last_turn_and_a_release_turn_does_not` in `crates/cicada/src/tests/runtime/operations.rs`,
  `an_actor_view_writes_its_last_turn_and_reads_an_older_view_without_one` in `crates/cicada/src/api/tests.rs`,
  `the_view_and_the_state_row_write_the_time_of_the_last_turn_null_before_the_first` and
  `a_turn_completed_over_http_sets_the_last_turn_and_one_released_leaves_it` in `crates/cicada-axum/tests/api.rs`,
  `both_routers_describe_the_last_turn_of_an_actor_view_as_optional_and_nullable` in
  `crates/cicada-axum/tests/openapi.rs`, and `get_actor_and_the_state_listing_return_the_time_of_the_last_turn` in
  `crates/cicada-client/tests/client.rs`. `docs/openapi.json` has the field.

### Fixed

- `cicada-actors`: `Cleanup::give_back(id)` checks that the main entry `id` is a request to a permit or placement pool
  before it looks for a main `{id}:release`. A main entry `id` that is no such request now fails the turn for good also
  when the main journal holds an `{id}:release`, as the rustdoc and the actors guide say; before, it returned `Ok` and
  hid the bug in the cleanup code. A run of a real take is unchanged. Upgrade: a cleanup in progress that replays such
  a misused `give_back` now fails for good and its run stays `cancelling`; fix the cleanup code, then send the run a
  public `Continue`. Covered by `give_back_of_a_main_entry_that_is_no_take_fails_for_good_with_or_without_a_release`
  in `crates/cicada-actors/tests/permits.rs`.

## 0.32.1 — 2026-12-08

A host command can give a default token for its server and exit with a code of its own without an error line; an empty
`RUST_LOG` no longer silences a node, and the check of host commands also covers their aliases.

### Added

- `cicada-app`: `CommandContext::default_token(token)`, next to `default_server`: the token of a host command's requests
  when no `--token`, `CICADA_TOKEN` or context gives one. A context that gives a server but no token takes it; a context
  whose headers hold `Authorization` keeps that header. It does not change the server, and goes to whatever server
  resolves, so a host whose token belongs to one server checks `server()` first. A blank token (empty after trimming)
  counts as none; `Debug` shows it as `***`. Covered by
  `the_host_s_default_token_comes_after_the_flag_the_variable_and_the_context` in `crates/cicada-app/src/config.rs`
  and `a_host_command_sends_the_host_s_default_token_only_when_no_other_token_is_given` in
  `crates/cicada-app/tests/cli.rs`.
- `cicada-app`: `cicada_app::Exit(pub u8)`, an error a host command of `App::command` returns
  (`Err(Exit(1).into())` or `Err(Exit(1))?`) to end the binary with that code and no `error:` line, after it printed
  its outcome. Only the outermost error counts: under `.context(…)`, in a `source()` chain, wrapped by
  `anyhow::Error::msg` or from a start hook, `tokens_with` or `node_config_for`, it is an ordinary error (`error: …`,
  exit code 1); from a task it is handled as any other task error. `run_with` gives `Err(AppError::Failed(_))` whose
  `exit_code()` is the code. Covered by
  `a_host_command_s_exit_gives_its_code_only_when_it_is_the_outermost_error` and
  `an_exit_from_other_host_code_is_an_ordinary_error` in `crates/cicada-app/tests/cli.rs` and
  `run_prints_no_error_line_for_a_host_command_s_exit_only` in `crates/cicada-app/src/lib.rs`.

### Fixed

- `cicada-app`: an empty or blank `RUST_LOG` counts as unset for the logging of `serve` and `worker`: the host's
  directives of `App::log_default` apply, else `info,sqlx=warn`. Before, `RUST_LOG=` made a filter that let nothing
  through, so the node logged nothing at all. A node that should log nothing sets `RUST_LOG=off`. Blank directives of
  `App::log_default("")` count as none too. Covered by
  `the_run_filter_takes_rust_log_else_the_host_s_directives_else_the_default` in `crates/cicada-app/src/logging.rs`.
- `cicada-app`: the check of host commands covers aliases. A host command whose alias (hidden or visible) is a built-in
  command's name or alias or another host command's name or alias, that shares a subcommand flag or flag alias with
  another host command, whose own `short_flag`, `long_flag` or their aliases is a reserved flag, or whose arguments have
  an alias of a reserved flag (`--context`, `--server`, `--token`, `-o`/`--output`, `-h`/`--help`, `-V`/`--version`) now
  fails every command line with exit code 2, naming the command and the alias or flag. Covered by
  `host_commands_that_shadow_a_built_in_one_are_refused` and `the_built_in_names_hold_the_aliases_of_the_tree` in
  `crates/cicada-app/src/command.rs` and `a_host_command_that_shadows_a_built_in_one_fails_every_command_line` in
  `crates/cicada-app/tests/cli.rs`.

## 0.32.0 — 2026-12-08

A flow step can tell that its delivery may have run it before, so a find-or-create effect knows when to look harder, and
each journal entry keeps the time of its turn, so a host shows a run's progress without steps that record the clock; a
flow takes and gives back a pool's permit or place, and an actor or a cleanup starts or cancels a child flow, with one
call each; start-up code sets up a permit or placement pool with one call, a scheduler's target reads its slot, and a
placement member stops waiting for a probe that hangs; the HTTP client waits for an actor's state with one call;
container outputs get a store on files under a folder, ready for production; and a host adds commands of its own to an
`App` binary and sets the help, the tokens and the log filter of its nodes. Every flow's contract changes: the nodes and
workers of a flow type upgrade in one maintenance window.

**BREAKING** for hosts of flows: every flow type's contract hash changes, Rust code that builds a `FlowState` by all
its fields adds `rerun: false`, and code that builds a `JournalEntry` by its fields adds `at: None`.

### Changed

- **BREAKING** `cicada-actors`: `FlowState` gains `rerun: bool` (ADR 0092), written only when true; a state saved
  without it reads false, so stored runs decode as before. The field is in the state schema, so the contract hash of
  every flow type changes (the test flow's is now
  `sha256:2b4dc7d869f2f5a751468f19f012cb4c142c7f01152def1209b1af94f2d45920`, with the `at` of ADR 0093). The hash is
  checked when a node starts and on each lease request of a worker, not on each claim: stop every old node and worker of
  a flow type before the new contract is registered (the maintenance window of "Changing a contract" in
  `docs/operations.md`), or move new runs to a new type name; only then does `Step::may_have_run` keep its promise. A
  `FlowState` literal with all its fields adds `rerun: false`. Covered by
  `rerun_reads_false_when_absent_and_is_written_only_when_true` in `crates/cicada-actors/src/flow.rs`,
  `the_contract_of_a_test_flow_matches_its_fixture` in `crates/cicada-actors/tests/wire_formats.rs`, and the sample
  service's contract snapshots.
- **BREAKING** `cicada-actors`: each `JournalEntry` variant gains `at: Option<Timestamp>` (ADR 0093), wire `at`, written
  only when set: the store time at the claim of the turn that saved the entry, or, for a closed wait, of the turn that
  closed it. An entry saved before reads `None` and writes back without it, so stored runs decode as before. The field
  is in the state schema, so every flow type's contract hash changes again, together with ADR 0092's `rerun` (the test
  flow's is now `sha256:2b4dc7d869f2f5a751468f19f012cb4c142c7f01152def1209b1af94f2d45920`): one maintenance window or
  a new type name covers both. Restored running and cancelling runs are created with `"rerun": true`. A `JournalEntry`
  literal adds `at: None`, and a pattern that names every field adds `..`. A reply turn that closes a wait still
  decides without the clock and only records its claim time. Covered by the journal time tests of
  `crates/cicada-actors/tests/flow.rs` (`each_new_entry_keeps_the_claim_time_of_its_turn_and_a_timeout_sets_its_own`
  to `an_old_journal_keeps_no_times_and_its_open_wait_takes_the_time_of_its_close`),
  `an_entry_without_a_time_reads_none_and_is_written_without_it` and `replay_ignores_the_time_of_an_entry` in
  `crates/cicada-actors/src/flow.rs`, `the_contract_of_a_test_flow_matches_its_fixture`, the sample service's contract
  snapshots and its state sample `flow-onboarding/timed.json`.

### Added

- `cicada-actors`: `Step::may_have_run()`, also on a `Cleanup` through its `Deref`, tells a step whether the delivery
  running it may have run its new step before without a commit (ADR 0092): true when the armed `Continue` was claimed
  before (`attempt > 1`: a retried error, a lost claim, a lease given back) or the run holds the `rerun` mark. A turn
  that re-arms the run in place of an armed `Continue` (a public `Continue` or `Start`, an operator retry, a redrive)
  sets the mark; a replayed sleep or deadline not yet due passes it on; a turn that saves an entry, closes a wait,
  parks, cancels, fails the main code for good or ends the run clears it. Within one life of a run it is never false
  when an earlier execution reached the same new step and did not commit; it cannot see a new life (a run deleted and
  created again, as a supervisor restart does). Read it before `step.run`, move it into the closure, and never branch
  flow code on it. Covered by the tests of `crates/cicada-actors/tests/flow.rs` from
  `a_run_without_failures_sees_false_at_every_step` to
  `a_run_created_marked_with_progress_sees_true_at_its_first_new_step`, and the doctest of `Step::may_have_run`.
- `cicada-actors`: `JournalEntry::at()` gives an entry's time (ADR 0093). `FlowState::at(id)` gives the time of the
  main entry `id`, `None` for no such entry or one saved before 0.32.0. `FlowState::selected_reply::<T>(id)` gives the
  kept reply to the main request `id`, decoded, once a closed wait of either journal selected it (a cleanup wait on a
  main request included), `Some(Err(..))` when it does not decode, and `None` for an id that is no main request or
  while no closed wait selected it (an open wait, a reply kept early, a first wait's loser, a reply a timed-out wait did
  not get). `FlowState::open_wait()` gives the wait the run is parked in or waits out: the last main entry while
  running, or the last cleanup entry while cancelling, when it is a wait without an outcome; `None` otherwise, also for
  the interrupted main wait of a cancelling or ended run. Covered by the doctests of the three readers and
  `the_state_gives_an_entrys_time_its_open_wait_and_the_reply_its_wait_selected` to
  `a_cleanup_wait_on_a_main_request_is_the_open_wait_and_selects_its_reply` in `crates/cicada-actors/tests/flow.rs`.
- `cicada-actors`: pool steps for flows, each a fixed sequence of steps a flow could write by hand (ADR 0091).
  `Step::take_permit(id, &Permits)` and `Step::take_place(id, &Placement, needs)` save a request under `id` whose
  request ID or holder id is the request's own message id, then a wait without a deadline under `{id}:wait`, and return
  the pool's one answer as is: `granted`, `refused`, `cancelled`, or `gone` for a place; bad needs are a permanent error
  before anything is sent. `Step::release(id)` sends a `Release` with the answer's ID and grant under `{id}:release`
  after a `granted`, and saves nothing otherwise. `Cleanup::give_back(id)` decides by the main journal: nothing before
  the take or after a main release, a `Release` of a main grant, and for an ask without an answer a `Cancel` under
  `{id}:cancel`, a wait under `{id}:wait` and a `Release` when the grant crossed the cancel. An `id` is at most 92
  characters, and the ids and the request ID are stored in saved journals: they never change. Code that moves from the
  hand-written recipe to these helpers changes its step ids: drain its running runs, or use a new type name. Covered by
  the tests from `take_permit_is_granted_in_one_wait_under_the_requests_own_id` to
  `give_back_before_the_take_sends_nothing` in `crates/cicada-actors/tests/permits.rs`, from
  `take_place_is_granted_with_its_node_under_the_requests_own_id` to `give_back_after_a_gone_place_sends_nothing` in
  `tests/placement.rs`, and the doctests of `take_permit` and `take_place`.
- `cicada-actors`: child flow helpers. `FlowRun::start_child_in(turn, input)` creates the run as a child of the turn's
  actor and starts it with the actor as its route, without a correlation id; it returns the `Start`'s id.
  `FlowOutcome::run()` gives the run's address of every variant, so an actor tells its runs' outcomes apart.
  `Cleanup::cancel_flow::<O>(id, timeout)` cancels the child run of the main `request_flow` `id`: `None` before the
  request, the outcome when a closed main wait has it (nothing sent), a `Cancel` under `{id}:cancel` and a wait with
  `timeout` under `{id}:wait` while the main code had no answer, and a `Cancel` and `TimedOut` after a timed-out main
  wait. A request that did not create its run as a child, and an `id` over 93 characters, fail the turn for good.
  Covered by `an_outcome_names_its_run_whatever_its_end` in `crates/cicada-actors/src/flow.rs`, the tests from
  `an_actor_starts_a_child_run_with_itself_as_the_caller` to
  `cancel_flow_of_a_run_that_is_no_child_or_of_a_long_id_fails_for_good` in
  `crates/cicada-actors/tests/flow_request.rs`, and the doctests of the three items.
- `cicada-actors`: `Permits::ensure(api, state)` and `Placement::ensure(api, state)` set a pool up from start-up code
  or a client, with any `ActorApi`, as `Scheduler::ensure` does, and return `true` when they created it. An existing
  permit pool gets one `Resize` with the state's capacity: a shrink revokes nothing, and its `maxWaiting` stays as
  created. An existing placement pool gets a `Configure` with the state's silence, node limit, line limit and holder
  limit, and every call then sends `Rearm`, which repairs a lost check; its alert target, nodes, holders and line stay,
  so a state's `alerts` counts only at the create (change it with `PlacementMsg::alerts`). Every call resets these
  settings, also ones an operator set: a rolling deploy undoes a `Resize { capacity: 0 }` pause or a `Configure`. Give
  every node the same settings; with different ones the last call the pool handles wins. No message or contract
  changes. Covered by the `ensure_` tests and `two_ensures_at_once_create_one_pool` in
  `crates/cicada-actors/tests/permits.rs`, the `ensure_` tests of `tests/placement.rs`, and the doctests of both calls.
- `cicada-actors`: `SLOT_HEADER`, the name of the header `cicada-slot` in which a scheduler's delivery carries its
  slot, and `Scheduler::slot(&Message)`, the slot a message carries: in a turn, `Scheduler::slot(turn.message())`.
  It gives `None` when the header is absent, as for a `Run` a client sent without a slot, and for any text not exactly
  in the form the scheduler writes (UTC to the second, `2026-11-13T02:00:00Z`): no offset, fraction, unpadded field or
  leap second. It reads only the header, so a relay or a `CopyHeaders` that names `cicada-slot` carries the slot
  onward. Covered by `a_target_reads_the_slot_of_a_delivery_and_none_for_a_run_now` in
  `crates/cicada-actors/tests/scheduler.rs`, the unit tests of `src/scheduler.rs` and the doctest of `Scheduler::slot`.
- `cicada-actors`: `MemberSettings::with_probe_timeout(timeout)`, with `probe_timeout()`, bounds the wait of a
  `PlacementMember` for its probe; zero is refused, and none, the default, waits as before. A probe that has not
  answered in time is dropped, which cancels what it awaits, and the round sends no offer, so the node goes silent at
  the pool by itself; the next round calls the probe again. The member logs one warning when probes start to time out
  and one info line when one answers in time again; a restart forgets this. A probe that blocks its thread without
  awaiting is not stopped. Covered by `a_zero_probe_timeout_is_refused` to
  `without_a_timeout_a_slow_probe_is_waited_for_and_offers` in `crates/cicada-actors/tests/placement_member.rs` and
  `probe_timeouts_are_logged_once_when_they_start_and_once_when_the_probe_answers_again` in
  `tests/placement_duplicate.rs`.
- `cicada-app`: `App::command(name, about, run)` adds a command of the host next to the built-in ones, also in a
  binary without types. A `clap::Args` type parses its arguments; `run` is async and gets them and a `CommandContext`,
  whose `server()` and `client(timeout)` find the server, token and headers as the operator commands do
  (`--server`/`--context`/`--token` before or after the command, the `CICADA_…` variables, the config file), with the
  host's `default_server` last. `Ok` exits 0, `Err` 1, refused arguments 2; `-o` is refused, and no logging or signal
  handler is set up. A host command named as a built-in one, two with one name, or arguments that use `--context`,
  `--server`, `--token`, `-o`, `-h`/`--help` or `-V`/`--version` fail every command line with exit code 2. From now
  on, a new built-in command or global flag is a breaking change for hosts that use its name. Covered by the host
  command tests of `crates/cicada-app/tests/cli.rs` and the unit tests of `src/command.rs` and `src/config.rs`.
- `cicada-app`: three hooks for the start of a node. `App::node_help(text)` prints a text after the help of `serve` and
  `worker`. `App::tokens_with(f)` acts as `App::tokens` with lines that only `serve` asks `f` for, once, before the
  store opens; no other command calls it, an error of `f` exits 1, a bad line 2 naming `App::tokens_with`, and the last
  call of `tokens` or `tokens_with` wins. With `tokens` or `tokens_with` and `--no-auth` or `CICADA_NO_AUTH=true`, the
  conflict is now reported before a bad line, which is no longer parsed. `App::log_default(directives)` replaces
  `info,sqlx=warn` when `RUST_LOG` is unset or does not parse; directives that do not parse fail `serve` and `worker`
  with exit code 2 before anything starts. Covered by `crates/cicada-app/tests/app.rs` (from
  `serve_asks_the_token_function_once_and_checks_its_tokens` to
  `bad_log_directives_fail_serve_and_worker_before_the_store_opens`), `tests/cli.rs` and `src/logging.rs`.
- `cicada-client`: `ActorClient::wait_state(&r, every, until)` reads the state of `r` at once and then every `every`
  until `until(state)` returns `Some(t)`, and returns `Ok(Some(t))`. It returns `Ok(None)` when the actor does not
  exist at a read, the first or a later one. A read that fails with a transport error (not one of a request the client
  cannot build) or with `408`, `429`, `502`, `503` or `504` is asked again after `every`, with no limit, and the error
  is dropped; any other error, `500` and a state that does not decode included, ends the wait and is returned. It has
  no deadline: wrap it in `tokio::time::timeout`; it only reads, so dropping it leaves nothing behind. An `every` of
  zero is `ClientError::Invalid`, before any request. The turn source and `HttpActorApi` share one crate-private rule
  for what is unavailable, and the retries of a send its transport half: a send still retries only `503` among the
  statuses, and no classification changes. Covered by the `wait_state_` tests of
  `crates/cicada-client/tests/client.rs`.
- `cicada-containers`: `FolderOutputStore`, an `OutputStore` on files under a folder, exported without a feature.
  `FolderOutputStore::new(root)` touches no disk; `folder(container)` gives a container's folder,
  `<root>/containers/<safe name>`, where the safe name is the name's first 64 characters in lower case, `-` and 16 hex
  digits of its SHA-256, so `Job` and `job` stay apart on a case-insensitive file system. The layout is stable and is
  that of Factory's store, so its folders read back: `logs.ndjson` (one synced record per append, a cut-off record is
  not read and the next append drops it), `files.json`, `blobs/<sha256>` and `tmp/`, with whole writes renamed into
  place. One process writes a root (one node, or every writer pinned to the node that has it); a root on a mount shared
  by several nodes is not supported, the exception to the `OutputStore` promise that the append guard holds on other
  nodes. `with_retention_days(NonZeroU32)` and `expire()`, called by the host such as from an hourly `App::task`,
  remove container folders whose last write is at least that many days old, for outputs whose actor is gone. Covered by
  the tests of `crates/cicada-containers/src/outputs/folder/tests.rs` (`check_output_store` twice beside another
  container, a folder written in the layout read back, the safe-name vectors, case kept apart, a cut-off append, two
  store values whose parallel appends give one `Conflict`, an equal and a replaced `put_file`, a damaged index, a
  missing root, and `expire` with file times set back) and the doctest of `FolderOutputStore`.

## 0.31.0 — 2026-12-07

A flow holds a permit and a place with one request and one wait each, and pins the actor it creates to a node, so a
run placed on a node runs its children there. The contracts of `cicada.permits` and `cicada.placement` change: nodes
upgrade in one maintenance window.

### Added

- `cicada-actors`: a flow run as the caller of the permit pool and the placement pool (ADR 0091).
  `PermitsMsg::AcquireWithReply { request, reply }` and `PlacementMsg::AskWithReply { holder, needs, reply }` act as
  `Acquire` and `Ask` with the run as the target. The checked helpers `PermitsMsg::acquire_with(request)` and
  `PlacementMsg::ask_with(holder, needs)` return the builder `Step::request` takes, so bad input fails in the flow
  before anything is sent:
  `step.request("permit", &pool, PermitsMsg::acquire_with(&id).map_err(HandlerError::permanent)?)`, then `step.wait`.
  A route gets exactly one answer, as the run's `Reply` with the request's headers and correlation id and the pool's
  retry policy: `granted` (in the request's commit, or later from the line), `refused`, `cancelled`, or from the placement
  pool `gone` when its node is declared gone before the run was told of its grant. It never gets `queued`, an audit's
  `check`, or `gone` after `granted`; its wait takes no deadline. A `Cancel` that takes a route's waiting request out
  of the line answers it `cancelled` in that commit, so a cleanup sends `Cancel` and waits on the main request with no
  race. A route whose run is the pool itself is refused for good. Covered by the flow tests of
  `crates/cicada-actors/tests/permits.rs` and `placement.rs` (from `a_flow_with_room_is_granted_in_one_wait` and
  `a_flow_is_granted_a_free_place_in_one_wait` on), the unit tests and doctests of `acquire_with` and `ask_with`, and
  `crates/cicada-actors/tests/wire_formats.rs`.
- `cicada-actors`: the permit pool watches the run of each route request and, on its deletion, frees its permits and
  takes its requests out of the queue, also when work the run started still runs (for routes only, this reverses ADR
  0058); actor requests stay unwatched. The placement pool already frees on a target's deletion. Covered by
  `a_deleted_run_frees_its_permit_and_the_next_waiter_is_granted`, `a_deleted_run_leaves_the_queue`,
  `a_run_that_releases_its_only_permit_is_unwatched` and `a_stopped_sent_by_a_client_frees_nothing`.
- `cicada-actors`: `Target::pinned_to(node)`, chained after `Target::create` or `Target::child`, creates the target of
  `step.send`, `step.request` or `step.request_flow` pinned to that claim owner (ADR 0052), in the commit that saves the
  entry. The pin is not saved in the journal: replay creates nothing and does not check it, and the flow state's
  contract is unchanged. An actor that exists keeps its own pin, or none. A pin on a target the send does not create
  (`Target::existing`) is a misuse, and a pin over 200 characters or with a NUL is refused at the commit, also when the
  target exists; both fail the turn permanently without effects or progress. Covered by
  `a_pinned_send_creates_its_target_pinned_and_replay_creates_nothing`,
  `a_pinned_create_of_an_existing_actor_keeps_its_pin` and
  `a_pin_without_a_create_or_out_of_bounds_fails_for_good_without_effects` in `crates/cicada-actors/tests/flow.rs`,
  `a_flow_request_pins_the_child_run_it_creates` in `crates/cicada-actors/tests/flow_request.rs`, and
  `a_pin_goes_in_the_outbox_and_needs_a_create` and the doctest of `Target::pinned_to` in
  `crates/cicada-actors/src/flow.rs`.

### Changed

- **BREAKING** `cicada-actors`: `PermitHolder`, `WaitingRequest`, `PlacementHolder`, `PlacementAsk` and the
  `PlacementMsg::TellGone` message gain `reply_request: Option<MessageId>`, and their `message_type` becomes
  `Option<String>`: an entry has exactly one of the two, and a state with both or neither does not decode. Stored
  states and messages with `messageType` only decode as before. `PermitNoticeKind` and `PlacementAnswerKind` gain
  `Cancelled`, so an exhaustive match needs the arm. The contracts of `cicada.permits` (now
  `sha256:fe4129f0f45e3180c09a213fc756b3b99236bf1b34495620aa63efc9963a5d46`) and `cicada.placement` (now
  `sha256:98521051861bc8f54686784f09fdae832f490aff7b5020c85362c3e67a387f83`) change, regenerated in
  `docs/reference/contracts`: a node with the old code meets a `ContractConflict`, so nodes upgrade in one maintenance
  window.

### Security

- All crates require `serde_json` 1.0.157 or later, and `Cargo.lock` takes it: 1.0.154 had RUSTSEC-2026-0650 (a
  crafted JSON input could bypass the nesting limit and overflow the stack, and `serve` parses JSON bodies from the
  network) and RUSTSEC-2026-0649 (a `RawValue` read from a `Map` skipped validation). A project that uses Cicada takes
  the fixed version at its next resolve.

## 0.30.2 — 2026-12-04

The skill archive and the guides document `serve`'s auth of 0.30.0 (`App::tokens`, `App::host_auth()`, `--no-auth`);
the 0.30.1 skill still named the removed `--tokens-file`. No code change for users; one internal cleanup.

### Changed

- `cicada` (internal): a node's start-up and `TestActorsBuilder::register` register a contract through one private
  helper, so they report a conflict or a store failure with the same problems and texts. No behaviour, public item,
  error or message changes; the start-up tests and `crates/cicada/tests/registration.rs` pass unchanged.

## 0.30.1 — 2026-12-04

Small helpers in `cicada-actors` for what hosts worked around or copied: a flow reads its run's address, a run starts
with one typed call, a cleanup knows why it runs, a run's state gives its outcome, and a scheduler or a dead-letters
actor is set up with one call. In `cicada`, a ready observer logs every turn, and a test node can register a type it
does not host. All additive.

### Added

- `cicada-actors`: `Step::address()`, the run's address, in main code and, through `Deref`, in a cleanup; a flow no
  longer parses it out of a step key. Covered by
  `main_code_and_cleanup_read_the_runs_address_and_the_cleanup_why_it_runs` in `crates/cicada-actors/tests/flow.rs`.
- `cicada-actors`: `Cleanup::failure()`, the run's failure reason when its main code failed for good, `None` when a
  `Cancel` stopped it. Covered by the same test.
- `cicada-actors`: `FlowRun::<F>::initial(input)`, the initial state typed by the flow, so a state of another output
  type does not compile; `run.start(api, input)`, from start-up code or a client of the node, creates the run with it
  and sends `Continue`, and returns whether it created the run; `run.start_in(turn, input)` does the same in a turn,
  as an independent run, and returns the id of the `Continue`. Both are safe to repeat, but a `Continue` to a running
  run re-arms it and restarts its count of failed attempts. Covered by `initial_builds_the_state_typed_by_the_flow`,
  `a_run_started_twice_is_created_once_and_ends_once` and `start_in_starts_an_independent_run_from_a_turn` in
  `crates/cicada-actors/tests/flow.rs`.
- `cicada-actors`: `FlowState::outcome(run)`, the `FlowOutcome` of an ended run as its reply route gets it, borrowing
  the output; `None` while running or cancelling. The runner builds its reply from it. Covered by
  `the_outcome_of_a_runs_state_is_what_its_reply_route_got` in `crates/cicada-actors/tests/flow_request.rs`.
- `cicada-actors`: `Scheduler::ensure(api, state)` creates the scheduler with `state`, or sends an existing one an
  `Update` with its schedule, target, message and retry policy (one attempt when `state` has none), then `Start`;
  safe to repeat. Covered by `ensure_creates_and_starts_a_scheduler_and_a_second_one_updates_it` and
  `ensure_with_a_state_without_retry_turns_an_old_policy_off` in `crates/cicada-actors/tests/scheduler.rs`.
- `cicada-actors`: `DeadLetters::ensure(api)` creates the dead-letters actor, of any name, and watches every actor
  from it; safe to repeat. Covered by `ensure_twice_keeps_one_actor_and_one_watch_and_records_a_failure` in
  `crates/cicada-actors/tests/dead_letters.rs`.
- `cicada`: `observer::TurnLog`, an observer that logs every turn under the target `cicada::turns`: `debug` when it
  starts (`from`, `attempt`), `info` when it is done (`from`, `took` in milliseconds, `sent`), retried (`retry`) or
  cancelled, `warn` when it failed (`from`, `took`), `debug` for each send after the end line (`to`, `sent_msg`,
  `sent_id`) and when it ended without a commit. Every line has `actor`, `msg` and `id`; no payload or state is
  logged. Each handler runs in the span `turn{actor msg}`, an `error_span` under the same target; a host's own span
  observer added after it wins. Add it with `.observe(TurnLog)`; it is not on by default. Covered by the
  `the_turn_log_*` tests and `a_span_observer_added_after_the_turn_log_wins` in
  `crates/cicada/src/tests/runtime/observer.rs`, and the span test in `crates/cicada/src/observer.rs`.
- `cicada`: `TestActorsBuilder::register::<A>()` registers the contract of `A` on the test node without hosting it,
  so a test can create, send to and watch actors that another node hosts. `build` registers it after the hosted
  types; a contract that does not build, is refused or conflicts with another of its name fails `build` with a
  `StartError` that names `A`. Covered by `a_test_node_registers_a_type_it_does_not_host_and_runs_no_turn_of_it` and
  `a_registered_type_whose_contract_conflicts_fails_build_with_a_start_error_naming_it` in
  `crates/cicada/tests/registration.rs`.

## 0.30.0 — 2026-12-03

`serve` no longer runs open by default: a web page in a browser on the same machine could reach an open node on
`127.0.0.1` and pause, purge, create or send. `serve` now starts only with auth from the host, its tokens
(`App::tokens`) or its own layer (`App::host_auth`), or with the operator's explicit `--no-auth` (ADR 0090, which
amends ADR 0087). The tokens file is gone: the host gives its tokens from its own config.

**BREAKING** for every binary that runs `serve`: give `App::tokens` or call `App::host_auth()` in the host, or pass
`--no-auth` (`CICADA_NO_AUTH=true`) where the API may be open. A deployment with `CICADA_TOKENS_FILE` moves its lines
into the host's config and passes them to `App::tokens`.

### Changed

- **BREAKING** `cicada-app`: `serve` fails with exit code 2 before it opens the store unless the host gives tokens
  with `App::tokens`, calls `App::host_auth()`, or the operator passes `--no-auth` or sets `CICADA_NO_AUTH=true`. The
  error names all three. The opt-out with `App::tokens` or `App::host_auth()` is a usage error, and so is a
  `CICADA_NO_AUTH` other than `true` or `false`. With `--no-auth`, `serve` logs a warning at every start, on loopback
  too, that anyone who reaches its address, a web page in a browser on the machine included, can use the API; with
  `App::host_auth()` alone it logs that the host authenticates. Covered by the tests of
  `crates/cicada-app/src/settings.rs`, `serve_without_auth_fails_before_the_store_opens`, `the_opt_out_with_the_host_s_auth_fails_before_the_store_opens` and
  `host_auth_alone_starts_and_the_host_s_layer_refuses` in `crates/cicada-app/tests/app.rs`, and
  `crates/cicada-app/tests/token_logs.rs`.
- **BREAKING** `cicada-app`: `serve --tokens-file` is removed, and a set `CICADA_TOKENS_FILE` fails `serve` with exit
  code 2 and an error that names `App::tokens`, so that no deployment loses its token check without a word. A host
  that keeps its tokens in a file reads it and passes the text to `App::tokens`. Covered by
  `a_bad_line_or_a_left_over_tokens_file_is_a_usage_error_before_the_store_opens` in `crates/cicada-app/tests/app.rs`.
- **BREAKING** sample service: its `serve` needs `API_TOKEN` (its bearer layer, now stated with `App::host_auth()`),
  `SAMPLE_TOKENS` or `CICADA_NO_AUTH=true`; the image no longer starts open. `API_TOKEN` with `SAMPLE_TOKENS` is
  refused (exit code 2). The E2E nodes set `CICADA_NO_AUTH=true`.

### Added

- `cicada-app`: `App::tokens(lines)` gives `serve` the bearer tokens it requires, from the host's own config: one
  `<scope> sha256:<64 hex digits>` per line (ADR 0087), comments and blank lines skipped. The last call wins. A line
  that does not parse, a hash given twice or lines without a token fail `serve` with exit code 2, naming `App::tokens`
  and the line number, never the text. `HttpContext::token_check` is true with it. Covered by the tests of
  `crates/cicada-app/src/tokens.rs` and the token tests of `crates/cicada-app/tests/app.rs`.
- `cicada-app`: `App::host_auth()` states that a layer of the host's own (`App::http`) authenticates the API, so
  `serve` starts without tokens. It changes no request; with `App::tokens` both checks run. Covered by
  `host_auth_alone_starts_and_the_host_s_layer_refuses` and `host_auth_with_tokens_runs_both_checks` in
  `crates/cicada-app/tests/app.rs`.
- `cicada-app`: `serve --no-auth` and `CICADA_NO_AUTH=true`, the explicit opt-out.
- Sample service: `SAMPLE_TOKENS`, the lines of `App::tokens` from the sample's environment. Covered by
  `with_sample_tokens_serve_checks_scoped_tokens` in `sample-service/tests/sample_service.rs`.

## 0.29.4 — 2026-12-02

`RUST_LOG=debug` no longer writes the secret environment of a container to the log: the logging of `App::run` keeps
bollard at `info`, and `cicada_app::log_filter` gives a host's own subscriber the same cap. A flow can write a log
line once per run instead of once per turn.

### Security

- `cicada-app`: the logging of `serve` and `worker` (`App::run`) never writes an event or span of the target `bollard`
  or `bollard::…` below `info`, whatever `RUST_LOG` says (`bollard=debug`, `bollard::docker=trace` and span directives
  such as `[run]=debug` included). bollard logs Docker request bodies, `secret_env` of a container included, at
  `debug`, also through the `log` crate. `RUST_LOG` that is missing or does not parse still means `info,sqlx=warn`;
  other output is unchanged. Covered by `the_logging_of_run_caps_bollard` in `crates/cicada-app/src/logging.rs`.

### Added

- `cicada-app`: `cicada_app::log_filter(directives)` returns the per-layer filter of `App::run`: the `EnvFilter` of
  `directives` with the cap on `bollard`, or the `ParseError` of a directive that does not parse. A host with its own
  subscriber puts it on each layer that writes:
  `registry().with(fmt::layer().with_filter(cicada_app::log_filter("debug")?)).init()`; a layer without it writes what
  its own filter lets through. Covered by the tests of `crates/cicada-app/src/logging.rs`, including a `log` record of
  target `bollard::docker` through the `log` bridge.
- `cicada-actors`: `Step::replaying()` is true while the journal holds saved entries ahead of this point of the flow, or
  once a helper of this execution suspended it. `if !step.replaying() { tracing::info!(…) }` between steps writes the
  line once per run, in the turn that first reaches it, at least once: a turn that fails before its commit, such as a
  step closure's retryable error, writes it again. Never put an effect that must not repeat there, and never branch on
  it or call a helper only under it. Over a `Cleanup` it reads the cleanup journal. Covered by
  `replaying_holds_ahead_of_saved_entries_and_after_a_suspension_in_the_same_execution` in
  `crates/cicada-actors/src/flow.rs` and
  `a_mark_under_not_replaying_is_noted_once_per_point_and_again_by_a_retried_turn` in
  `crates/cicada-actors/tests/flow.rs`.

## 0.29.3 — 2026-12-02

A host that adds HTTP routes to `serve` can see the address `serve` listens on, and a closed stdout no longer stops
`serve`.

### Added

- `cicada-app`: `App::http_with(|router, system, ctx| …)` works as `App::http` and also gives the function an
  `HttpContext` (`cicada_app::HttpContext`, `#[non_exhaustive]`, built only by `App`): `listen`, the address `serve` is
  bound to (the real port for `--listen 127.0.0.1:0`, the address of `Listening on http://…`), and `token_check`,
  whether `serve` checks the tokens of `--tokens-file` or `CICADA_TOKENS_FILE`. Routes a host merges are never checked
  by the tokens file (ADR 0087), so a host can merge routes without a check of its own only when
  `ctx.listen.ip().is_loopback()`. Functions of `App::http` and `App::http_with` apply in the order of the calls;
  `App::http` is unchanged. Covered by `http_with_sees_the_bound_address_of_port_0`,
  `http_with_sees_whether_serve_checks_tokens` and `http_and_http_with_apply_in_the_order_of_the_calls` in
  `crates/cicada-app/tests/app.rs`.

### Fixed

- `cicada-app`: `serve` with a closed stdout (`… serve | head -1`, a log shipper that restarts, a closed terminal) goes
  on serving. A failed write or flush of `Listening on http://<address>` is logged once as the warning
  `cannot write "Listening on" to the output: …` instead of stopping the node with `cannot write to the output` and
  exit code 1; the line is unchanged when stdout works. Covered by
  `serve_goes_on_serving_when_the_write_of_listening_on_fails` in `crates/cicada-app/tests/tasks.rs`,
  `a_failed_write_of_listening_on_is_logged_as_a_warning` in `crates/cicada-app/tests/output_logs.rs`, and
  `the_binary_with_a_closed_stdout_serves_and_stops_on_sigterm_with_exit_code_0` in
  `sample-service/tests/sample_service.rs`.

## 0.29.2 — 2026-11-30

A container can get resource limits (ulimits), such as no core dumps for a container that holds secret files.

### Added

- `cicada-containers`: ulimits. `ContainerSpec::ulimits` is a map from a limit's name to a `Ulimit { soft, hard }`
  (`Ulimit::new(soft, hard)`, -1 for unlimited), passed to Docker's create as `HostConfig.Ulimits`; empty by default,
  so no container changes. `core` with soft and hard limit 0 keeps a crash from writing a core dump, which could put
  a secret file on a volume. Both runtimes fail `create` with `InvalidSpec`, before anything is looked up or made, for
  a name outside Docker's list (`core`, `cpu`, `data`, `fsize`, `locks`, `memlock`, `msgqueue`, `nice`, `nofile`,
  `nproc`, `rss`, `rtprio`, `rttime`, `sigpending`, `stack`), a limit below -1 or a soft limit above the hard one;
  Docker would accept those at create and fail only at start. A valid limit the host does not allow, such as `nofile`
  unlimited, still fails at start. Covered by the unit tests of `spec.rs`, `fake.rs` and `docker/map.rs` and the E2E
  class `ContainerDockerTest`.

## 0.29.1 — 2026-11-30

The OpenAPI document describes the token check of `serve`: which token each route needs, the refusals, and the problem
types a client classifies on. The rules a worker over HTTP keeps are numbered W1–W12 in ADR 0089, and the fixtures hold
them with a conformance app for workers in other languages. The referee `cicada-conformance` judges a worker in any
language against those rules, and `cicada-conformance-app` is the reference worker that passes them.

### Added

- The OpenAPI document (`GET /openapi.json`, `docs/openapi.json`) declares the security scheme `bearer` (HTTP bearer)
  and gives every operation its `security`: `[{"bearer": ["worker"]}]` for the routes a worker token reaches,
  `[{"bearer": ["operator"]}]` for the others and `[]` for the open `GET /health`. Every operation that needs a token
  describes a `401` problem answer, and every one that needs `operator` a `403`. `Problem.type` lists every problem
  type as `examples`, without an `enum`, so a type added later does not break a generated client. Both routers'
  documents have them; a host that mounts the routers itself applies its own check. No route or behaviour changes.
- `cicada-axum`: the route table of the token check, public: `Scope`, `OPEN_ROUTES`, `WORKER_ROUTES` and
  `route_scope(method, template)`. `serve`'s check and the document read the same lists, so they cannot drift.
- `cicada`: `api::problem_types::ALL`, every problem type URI, defined from the same list as the constants.
- `fixtures/worker.json`, a fifth portable fixture (ADR 0089): the rules W1–W12 of a worker over HTTP by id, title and
  source ADRs, and the conformance app, one actor type `conformance.probe` with its contract text, its hash, what each
  message (`Ping`, `Sleep`, `Fail`, `Send`) does and optional start-up steps. A worker author implements it to run the
  referee against their worker. The release's `cicada-fixtures-vX.Y.Z.tar.gz` holds it; no behaviour changes.
- `cicada-conformance`, the referee of a worker over HTTP (a new workspace crate, not published; install it with
  `cargo install --git https://github.com/helico-tech/cicada.rs --tag vX.Y.Z cicada-conformance`).
  `cicada-conformance --command '<shell command>'` starts the worker once per scenario with `CICADA_SERVER`,
  `CICADA_TOKEN` and `CICADA_NODE_ID` set, serves the lease routes, type registration and the actor API on the real
  wire format, records every call with its time and judges the rules W1–W12 of ADR 0089 in 25 scenarios, normal ones
  and faults (lost and failed answers, a lost lease, rejections, a cancel request, malformed answers, a redirect, a
  `401`, a contract mismatch, a stop during a turn), run at once in real time. It writes a JSON report (format 1: per
  rule pass, fail or not applicable, W8 and W12 marked as partly judged) to stdout or `--report <file>`, one line per
  rule to stderr, and exits 0, 1 when a rule fails, or 2 for a usage error or a worker that never called; `--only
  <scenario>` runs one. The library takes a `Launcher` for other ways to start a worker. The workspace tests run the
  Rust worker over HTTP through every scenario.
- `cicada-conformance-app`, a second binary of `cicada-conformance` that `cargo install` installs with the referee: the
  reference worker, an `App` that hosts the conformance app and runs its start-up steps.
  `cicada-conformance --command 'cicada-conformance-app worker --server "$CICADA_SERVER"'` shows what a passing run
  looks like. The workspace tests run it through every scenario in a cleared environment, so a change that makes
  `worker --server` of an `App` break a rule fails `cargo test`. The contract of `fixtures/worker.json` is the one the
  Rust actor derives (with `$schema`, `title` and `format`); ports copy its text.

## 0.29.0 — 2026-11-30

Start-up code reaches the actors through one API: `App::on_start` and `App::task` get an `Arc<dyn ActorApi>`, which the
node on the store implements, and a worker over HTTP runs them through `HttpActorApi`. A flow can run a container job
directly: `ContainerMsg::StartWithReply` takes a flow's reply route, and the container actor sends the end through it,
so `Step::request` with `Target::child` and `Step::wait` replace the small actor that passed the end on (ADR 0085).
`serve` can require scoped bearer tokens from a tokens file.

**BREAKING** for hosts with `App::on_start` or `App::task`: their functions take an `Arc<dyn ActorApi>` instead of an
`ActorSystem`, a refusal is an error, and store-only calls go through `store_node()`.

**BREAKING** for hosts of container jobs: `ContainerMsg` gains a variant and `ContainerState` a field, so the contract
hash of every container job type changes. Their type names are the hosts', so follow `docs/operations.md`, "Changing a
contract", for each. Owner types whose messages take a `ContainerEnded` do not change.

### Added

- `cicada-containers`: a flow as the caller of a container actor. `ContainerMsg::StartWithReply { reply }`, with
  `reply` a `ReplyTo<ContainerEnd>` that `Step::request` builds, acts as `Start` and sends the `ContainerEnd` alone
  through the route in the commit that records it, after the collection when the actor has an output store; it carries
  the correlation id of the message that last armed the poll and has no retry policy. No progress is read for a route.
  `ContainerState::reply` saves the route; absent is none, so a state saved by 0.28 decodes, and a state with both a
  `target` and a `reply` does not. A route has one caller: the first `StartWithReply` saves it, the same route again
  only re-arms and on an ended container sends the saved end again, and another route, a route after a target `Start`
  and a `Start` after a route fail for good and save nothing. A send the registry refuses (the run's type is not
  registered) is saved as `undelivered`, as for a target. Keep the run until its container is removed: a reply to a
  deleted run rejects every commit that records the end. Create the container with `Target::child` and send it
  `Remove` from the flow. `cicada-containers` now depends on `cicada-actors`. Covered by
  `crates/cicada-containers/tests/actor.rs` (the `test.caller` flow and its scenarios) and the unit tests of
  `actor/wire.rs`.
- `cicada-app`: scoped bearer tokens for `serve` (ADR 0087). `serve --tokens-file PATH` (or `CICADA_TOKENS_FILE`) turns
  the check on; without it `serve` stays open as before and logs "API token check off", as a warning when it listens
  beyond loopback. Each line of the file is `<scope> sha256:<64 hex>` (either case), with `#` comments and blank lines;
  a missing or malformed file, an unknown scope, a repeated hash or no tokens is a usage error (exit code 2) before the
  store opens, naming the flag or variable and the line number, never the line's text. The server hashes the presented
  token with SHA-256 and compares it with every stored hash in constant time; a token under 32 characters is refused
  unhashed. A `worker` token reaches `GET /types`, `GET`/`PUT /types/{name}`, the four `POST /leases…` routes, create
  (`PUT /actors/{type}/{key}`), send (`POST /actors/{type}/{key}/messages`) and `PUT /watches`; an `operator` token
  every route; `GET` and `HEAD` of `/health` and `/ready` none. Routes match by method and route template, also under a
  prefix a host nests the API under, and a request that matches no route needs `operator`. No known token is `401
  urn:cicada:problem:unauthorized` with `WWW-Authenticate: Bearer realm="cicada"`; a worker token on another route is
  `403 urn:cicada:problem:forbidden` ("needs the operator scope"); both constants are in `cicada::api::problem_types`.
  Neither answers nor logs hold the token. The check wraps the API before the functions of `App::http`, so a host's
  layers run first and routes it merges are not checked. A worker token keeps workers off the admin and read routes, not
  off the data: it leases any registered type, registers contracts, and creates and sends to any type. Covered by the
  unit tests of `tokens.rs` and `settings.rs`, the token tests of `crates/cicada-app/tests/app.rs` and `token_logs.rs`,
  and the E2E class `SampleExecutorTest`, whose server now uses a tokens file.
- `cicada-client` and `cicada-app`: start hooks and tasks in a worker over HTTP (ADR 0088). `worker --server` runs each
  `App::on_start` function, in order, after the worker registered its contracts and started leasing, then the
  `App::task` tasks, all with a `cicada_client::HttpActorApi`; the usage error that refused them, and its help sentence,
  are gone. `HttpActorApi::new(client, &worker)` is public: the client with the worker's id and hosted types. Create is
  `PUT /actors/{address}` (`201`/`200`), send `POST /actors/{address}/messages` (`202`/`200`, keeping the client's
  same-id retry of three attempts on transport errors and `503`), watch `PUT /watches` (`201`/`200`), all covered by the
  `worker` scope of `serve --tokens-file`; `store_node()` is `None`. Errors go by the response's HTTP status: `400`,
  `409`, `413`, `422` are `Invalid`; a `404` of `no-such-type` or `no-such-instance` is that kind, any other `404`
  `Fatal`; `408`, `429`, `502`, `503`, `504`, transport failures and timeouts `Unavailable`; `401`, `403`, `500`, any
  other status, an unreadable success body and, with a client that follows no redirect (as the worker's), a redirect
  `Fatal`; a client that follows redirects gives up after too many with `Unavailable`. `fixtures/status.json` gains this
  as its `actorApi` member (format still 1). A hook error stops the worker and exits 1; a stop during a hook exits 0; a
  worker that stops by itself during a hook or the tasks exits 1 with its error, the tasks getting their `Stopping` and
  grace period; a task that ends early exits 1. `cicada_client::SendReceipt` is now a re-export of
  `cicada::runtime::SendReceipt`, with the same fields and derives. The sample service's start hook, over HTTP only,
  creates `e2e.counter/started-<worker id>` and sends it one step with that id. Covered by
  `crates/cicada-client/tests/actor_api.rs`, the classifier test in `crates/cicada-client/src/actor_api.rs`,
  `crates/cicada-app/tests/worker_http.rs`, `sample-service/tests/sample_service.rs` and the E2E class
  `SampleExecutorTest`.

### Changed

- **BREAKING:** `App::on_start` and `App::task` give their functions an `Arc<dyn ActorApi>` (ADR 0086), a new
  object-safe trait in `cicada::runtime`, re-exported at the root, that `ActorSystem` implements. It has `node_id`,
  `hosted_types`, `create_actor_with` (`true` when created, `false` when the actor existed), `send_message` (a new
  `SendReceipt { id, deliver_at, duplicate }`; a repeated id is `Ok` with `duplicate: true`), `watch` (`true` when the
  watch is new) and `store_node` (`Some` node on the store, `None` by default). The typed `create`, `create_with`,
  `send` and `send_with` are inherent methods of `dyn ActorApi`, so a hook needs no import. A refusal is an
  `ActorApiError` (`#[non_exhaustive]`): `NoSuchType`, `NoSuchInstance`, `Invalid` (a bad state, address, message type
  or payload, an id conflict, a watcher without `Failed` and `Stopped`), `Unavailable` (an unavailable store) or `Fatal`
  (corrupt stored data, a node that cannot start); the public `impl From<OpError> for ActorApiError` is this mapping. A
  `?` in a hook now stops on a refusal that passed before, such as `CreateActorResult::NoSuchType`. To upgrade: a hook
  that matched `CreateActorResult`, `SendResult` or `WatchResult` matches the new results; one that used a call not on
  the trait takes `system.store_node()` first, and `member.run(system, …)` of a placement member becomes
  `member.run(node, …)` with that node. `App::http` keeps `&ActorSystem`. Covered by `crates/cicada/tests/actor_api.rs`,
  `crates/cicada/src/tests/sqlite/actor_api.rs` and the hooks and tasks tests of `cicada-app`.
- **BREAKING** `cicada-containers`: an exhaustive `match` on `ContainerMsg` needs a `StartWithReply` arm, and a
  `ContainerState` literal needs `reply: None`. The contract of every container job type changes (see above).

## 0.28.1 — 2026-11-29

A container can get small secret files on a tmpfs at its start, read a network without creating it, choose when
its image is pulled and set namespaced sysctls. A turn observer can set the `tracing` span a handler runs in, so a work
id reaches every log line. A ready-made actor that answers a request in a later turn (permit pool, placement pool, job
graph) keeps the requester's headers and correlation id, and a topic subscriber can ask for retries. A test can host a
probe in place of a neighbour, `GET /workers` lists the workers seen in lease requests, a helper makes untrusted
text and JSON storable, config file errors no longer quote the file, and the guides show how to reply to a
caller that may be gone. This release also holds what was prepared as 0.27.1 and 0.28.0, which were not tagged.

**BREAKING** for hosts of `cicada.permits`, `cicada.placement`, `cicada.job-graph` and `cicada.topic`: their contracts
change. Their type names are fixed, so follow `docs/operations.md`, "Changing a contract", with one maintenance window
for all four.

### Added

- `cicada-containers`: a pull policy. `ContainerSpec::pull` is a `PullPolicy`: `IfMissing` (the default, as before),
  `Never` or `Always`. It acts only when `create` makes a container; a create of an existing name pulls nothing. With
  `Never` a missing image fails with `ImageNotFound` and no registry is contacted, so a local image such as
  `factory/proxy:dev` is never pulled from someone else's namespace on Docker Hub. With `Always` every create that
  makes a container pulls first, and a failed pull fails it, never falling back to the local image. The fake models no
  images, so the policy changes nothing there. Covered by the unit tests of `docker/map.rs` and the E2E class
  `ContainerDockerTest`.
- `cicada-containers`: sysctls. `ContainerSpec::sysctls` is a map of namespaced kernel parameters, such as
  `net.ipv4.ip_forward` = `0`, passed to Docker's create; empty by default. Allowed: `net.*`, `fs.mqueue.*`, the IPC
  sysctls `kernel.msgmax`, `kernel.msgmnb`, `kernel.msgmni`, `kernel.sem`, `kernel.shmall`, `kernel.shmmax`,
  `kernel.shmmni`, `kernel.shm_rmid_forced`, and `kernel.domainname` (not `kernel.hostname`). Both runtimes fail
  `create` with `InvalidSpec`, before anything is looked up or made, for another name (Docker would accept it at create
  and fail only at start), an empty one, one with whitespace, `=` or a control character, or a value with a control
  character; a value may hold spaces. Covered by the unit tests of `spec.rs`, `fake.rs` and `docker/map.rs` and the E2E
  class `ContainerDockerTest`.
- `cicada-actors`: a topic subscriber's retry policy. `TopicMsg::Subscribe` has `retry: Option<RetryPolicy>`, built
  with `TopicMsg::subscribe(subscriber)` or `TopicMsg::subscribe_with_retry(subscriber, policy)`; none by default, as
  before. The topic stores it in `TopicState::retries`, a list of `SubscriberRetry { subscriber, retry }` read with
  `TopicState::retry_of(subscriber)`, and sends each delivery to that subscriber with the policy it holds when the
  delivery runs, so its failed turns are tried again before the message ends `failed` in dead letters. A repeated `Subscribe` keeps the subscriber's place and
  replaces its policy, `None` included; `Unsubscribe`, and the topic dropping a subscriber after a rejected delivery,
  remove it. A retried turn runs later, so later deliveries can overtake it at the subscriber. Covered by
  `crates/cicada-actors/tests/topic.rs` (section "A subscriber's deliveries can be retried") and `wire_formats.rs`.
- `cicada-containers`: secret files on a tmpfs. `ContainerSpec::secret_files` makes a container wait for them, and
  `ContainerRuntime::start_with_files(name, files)` starts it and writes each file onto a tmpfs of it, owned by the
  container's user with its mode, before the command runs; `start` of such a container runs it with none. At most 16
  files of at most 64 KiB, each in the folder of a tmpfs; a started container gets none. Docker wraps the entrypoint in
  a fixed `/bin/sh` script that reads the files from the container's stdin, so the image needs `/bin/sh`, `dd` and
  `chmod` (busybox or coreutils); a broken stream or an unwritable tmpfs exits 1 with a `cicada:` message before the
  command runs. The contents never reach the container's config, command line, logs or a layer. The container actor
  takes them from `Inputs::secret_files`, built at each start and never stored; its contract does not change.
  `FakeRuntime` keeps them (`secret_files(name)`) and logs paths and lengths only. A host's own runtime gets a default
  `start_with_files`, which calls `start` without files and fails with `Unsupported` with any; the actor then ends
  the container `notStarted`.
- `cicada-containers`: read a network without creating it. `ContainerRuntime::inspect_network(name)` returns the
  network named exactly `name` as a `NetworkInfo` (`#[non_exhaustive]`: `name`, `internal`, `isolated`, `labels`;
  `NetworkInfo::new(name)`), or `None` when there is none, so a host can check a network name from a caller before
  trusting it and a stale name leaves no network behind. Docker treats a network whose name differs, such as one whose
  id starts with `name`, as missing, and reports `isolated` as `false` below Docker 28 (API 1.48), so a check fails
  closed. `FakeRuntime` answers from the networks it ensured, with `Call::InspectNetwork` and
  `Method::InspectNetwork`. A host's own runtime gets a default that fails with `Unsupported`.
- `cicada`: a turn observer can set the `tracing` span a turn's handler runs in, with `TurnStart::set_span(span)`.
  Nodes and HTTP workers run the handler's future inside it, so a span built from the message's headers puts a
  business work id on every log line of the handler and of the code it awaits (`work_id=jira:ABC-123`). One span per
  turn: the last observer that sets one wins, and one whose `turn_started` panics sets none. The span ends when the
  handler returns or times out; loading, the effect checks and the commit run outside it. A turn without one runs as
  before. `tracing::Span` (tracing 0.1) is now part of the public API.
- `cicada-test`: `Probe<R>`, a fake actor for any `ActorRef`, hosted in `TestActors` in place of the real type with
  `node.host(probe.clone())`. Its state is a `serde_json::Value` it never writes, so any initial state is accepted.
  `probe.received()` returns one `Received { message, from, to, correlation_id }` per message, decoded as `R::Message`,
  in order of first arrival; a message handled again keeps its one entry, and clones share the record.
  `Probe::new()` only records; `Probe::replying(|r| ..)` answers with `Option<ProbeReply>`, built with
  `ProbeReply::to_sender(&value)` or `ProbeReply::to(address, &value)` and carrying the request's correlation id
  unless `.correlation_id(id)` sets one. A reply that cannot be sent (no sender, a value that does not encode, an
  address the registry refuses) fails the turn with an error naming the cause. A message that cannot be decoded never
  reaches the probe. Covered by `crates/cicada-test/tests/probe.rs`.
- `cicada-examples`: the cart tests of the request and reply example use probes for pricing instead of hand-written
  fakes, and check what pricing received.
- `cicada`, `cicada-axum`, `cicada-client`: a worker list (ADR 0084). Each accepted lease request records its owner
  and type names in a new `workers` table, at most once per 10 s per serving system, stamped with store time; a refused
  request records nothing, and a failed write is logged without failing the lease. `ActorSystem::workers()`,
  `GET /workers` (`listWorkers`, on `actor_api` and `actor_api_read`) and `ActorClient::workers()` list them by id
  with `hosted`, `firstSeen`, `lastSeen`, `runningTurns` and a status: `alive` under 30 s or while the worker holds a
  valid lease, `suspect` under 2 min, else `dead`. Rows last seen over a day ago go, unless the worker holds a lease.
  Display only: leases, sweeps, node liveness and placement never read it, and workers stay out of `GET /nodes`.
  Schema migration 9 adds the table on SQLite and PostgreSQL; it is additive, so running 0.27.0 nodes keep working,
  but a 0.27.0 binary refuses the migrated database on restart. An older server answers `ActorClient::workers()` with
  `404`. Covered by `crates/cicada/src/tests/runtime/workers.rs`, the conformance cases `workers_*` and the upgrade
  tests from schema 8.
- `cicada`: `runtime::limits::storable_text` and `storable_value`, which make untrusted text and JSON fit a payload or
  a state. `storable_text` replaces every NUL with U+FFFD. `storable_value(&value, max_depth)` returns a copy with NUL
  replaced in every string and key, key order kept, or `NotStorable::TooDeep` when the value is deeper than
  `max_depth` (never cut) and `NotStorable::KeyClash` when two keys become equal. Pass the room left at the value's
  place, such as `MAX_DEPTH - 1` for a field of a struct state. The container actor's logs, reasons and progress and
  the core's failure reasons use `storable_text`, with the same output as before.

### Changed

- **BREAKING** `cicada-actors`: the permit pool, the placement pool and the job graph keep the headers of the request
  they answer in a later turn. `WaitingRequest`, `PermitHolder`, `PlacementAsk`, `PlacementHolder` and `JobGraphState`
  gain `headers: BTreeMap<String, String>` and `correlation_id: Option<String>`, so a struct literal of one must add
  them. They hold the headers of the `Acquire`, the `Ask` or the run's first `Start`, without trace context
  (`traceparent`, `tracestate`, `baggage`, `cicada-link-*`), taken in name order within 1,024 bytes of names and
  values (a header that does not fit is skipped with a `warn` line that names it), and its correlation id. A repeated
  `Acquire` or `Ask` keeps the first one's, and so does a repeated `Start`. Each `Notify` and `TellGone` of a pool, and
  each `Dispatch`, `SendCancel` and `Report` of a run, carries them, so `CopyHeaders` carries them on to the notice,
  answer, `JobStart`, `JobCancel` or `JobGraphEnd`; a `Report` sent by another actor sends the `JobGraphEnd` with them
  directly. Those answers now take the correlation id of the request, not that of the turn that sends them. A request
  without a header stores none, so its answer still gets that header of the turn that sends it: set the work id on
  every message of a piece of work. Trace context is set again by the telemetry on the step message, so the answer's
  trace continues from the turn that caused it; a host whose propagator writes other trace headers (B3, Jaeger) has
  those stored, and its answers continue the request's trace. Covered by `crates/cicada-actors/tests/permits.rs`,
  `placement.rs` and `job_graph.rs` and the unit tests of `crates/cicada-actors/src/headers.rs`.
- **BREAKING** `cicada-actors`: the state schemas of `cicada.permits`, `cicada.placement` and `cicada.job-graph` gain
  the two fields, optional, left out of the JSON when empty, so stored state decodes; their contract hashes change, so
  a node with the old code meets a `ContractConflict`. Decoding refuses stored headers with trace context, past the
  1,024-byte bound, or out of the limits of a message's headers and correlation id.
- `cicada`: the doc of `CopyHeaders` names which ready-made actors keep a request's headers and which cannot (the
  batcher, the dead letters, the supervisor's restarts and a debouncer's manual `Flush`).
- **BREAKING** `cicada-actors`: the message and state schemas of `cicada.topic` gain the optional `retry` of
  `Subscribe` and `retries`, so its contract hash changes. A `Subscribe` and a stored state without them still decode
  and encode as before, but a struct literal of `TopicMsg::Subscribe` must add `retry` (or use
  `TopicMsg::subscribe`), and a `TopicState` literal `retries`. Subscriber lists and pending `Publish` and `Deliver`
  messages are lost in the maintenance window: subscribe again after it.
- `cicada-examples`: the node-down example subscribes its pager with `TopicMsg::subscribe`.
- `cicada-actors`, docs only: the rustdoc of `ReplyRoute::send` says to send a reply to a caller that may be gone from
  a self-message's turn, so a missing caller fails only that message (cause `commit`) and the turn that did the work
  commits; a reply sent in the working turn makes the whole turn fail. Covered by
  `crates/cicada-actors/tests/reply_route.rs`.

### Fixed

- `cicada-app`: a config file that does not parse gives `cannot read <path>: not a valid config at line <l>, column
  <c>`, and no longer quotes the file's text, so a token in it cannot reach a log through the error.

## 0.27.0 — 2026-11-29

A flow run now ends in one of three ways: done with the output its code returns, cancelled, or failed with a reason.
An error of the flow code on the last attempt no longer leaves the run running with nothing armed. A run can be the
target of a request: a flow or an actor starts it with a reply route and gets one outcome when it ends. The observer
`CopyHeaders` carries a business work id header through every send of a piece of work, and the scheduler and the
container actor keep the correlation id.

**BREAKING** for every flow: each `Flow` impl adds `type Output` (`()` for none), `FlowMsg` has a new variant `Start`,
and the contract of every flow type changes. Follow `docs/operations.md`, "Changing a contract": a new type name, or a
maintenance window.

### Added

- `cicada-actors`: `FlowMsg::Start { reply }` starts a run with a reply route (ADR 0081). The route is a
  `ReplyRoute<FlowOutcome<Value>>`, the same wire for every output type; `FlowMsg::start(route)` builds it from a typed
  `ReplyTo<FlowOutcome<O>>` or `ReplyRoute<FlowOutcome<O>>`. A run has one caller: it saves the first route (an actor
  route without a correlation id with the `Start`'s), a `Start` with the same route only restarts, and one with another
  route fails for good. On a running or cancelling run `Start` then acts as a host `Continue`; on an ended run without
  a route it saves the route and replies at once.
- `cicada-actors`: `FlowOutcome<O>`, tagged by `type`: `FlowDone { run, output }`, `FlowCancelled { run }` and
  `FlowFailed { run, reason }`, where `run` is the run's address. The turn that ends a run with a route arms a
  `Continue`, and that `Continue`, or any later one while the outcome is not sent, sends the outcome through the route
  in a turn of its own, so a deleted caller fails only that message and a public `Continue` sends it again. A run
  without a route sends nothing. An actor caller's family holds the three variants by name and fields.
- `cicada-actors`: `Step::request_flow::<F>(id, target)` sends the `Start` as a request and returns a
  `Request<FlowOutcome<F::Output>>`; the target is a `Target::child` or `Target::create` of the run with its
  `FlowState<F::Input, F::Output>`, so the run and its `Start` commit with the request entry. Covered by
  `crates/cicada-actors/tests/flow_request.rs`.
- `cicada`: `observer::CopyHeaders`, a ready-made observer. `CopyHeaders::new(["work-id"])` copies each named header
  of a turn's message to every send of the turn, timers included, so a business work id follows a piece of work
  through actors, replies and timers, on nodes and on HTTP workers. A send that sets the header keeps its own value; a
  name the header limits refuse is a `HeaderNameError` at the start. Covered by `crates/cicada-test/tests/copy_headers.rs`
  and the worker parity test.

### Changed

- **BREAKING** `cicada-actors`: `Flow` has `type Output`, and `Flow::run` returns `Result<Self::Output, HandlerError>`.
  A flow without a result writes `type Output = ();` and keeps returning `Ok(())`. A done run keeps the output in its
  state; an output that does not encode, holds a NUL or is more than 60 levels deep fails the turn for good and
  leaves the run running (ADR 0080).
- **BREAKING** `cicada-actors`: `FlowState<I>` is now `FlowState<I, O = ()>`, with `output: Option<O>` (only on a done
  run, read as `null` when absent) and `failure: Option<String>`. `FlowState::new(input)` needs its output type pinned
  when nothing else does: write `FlowState::<_>::new(input)` or annotate the binding.
- **BREAKING** `cicada-actors`: `FlowStatus::Failed`, a final status like done and cancelled. An error of the flow code
  (returned by `run`, or a step's error, even one the flow catches) that is permanent, or on the last attempt of the
  `Continue`'s retry policy (`failures + 1`, as the core counts; at once without a policy), no longer fails the turn:
  the turn keeps the error's text as `failure`, marks the run cancelling and arms the cleanup, as a `Cancel` does, and
  a successful `on_cancel` then ends the run `failed`. Cleanup code that fails the same way ends the run `failed` at
  once, with `cleanup: ` and the error in the reason. The reason has NUL replaced by U+FFFD and is cut at 1,000
  characters. A failed run ignores `Continue`, `Reply` and `Cancel`; a new job needs a new run key. Covered by
  `the_last_attempt_of_a_failing_step_starts_the_cleanup_and_the_run_ends_failed`,
  `a_failed_main_code_runs_the_cleanup_that_frees_its_resources`, `cleanup_code_out_of_retries_ends_the_run_failed_at_once`
  and the other tests under "How a run ends" in `crates/cicada-actors/tests/flow.rs`.
- **BREAKING** `cicada-actors`: a flow-code failure no longer sends watchers a `Failed` notice, leaves no dead letter,
  and is no longer recovered by a public `Continue`: it is the run's `failed` status. The runner's own refusals (replay
  mismatches, invalid saved state, values that fail the save check), failures while applying an entry, killed turns
  and panics fail the turn as before and leave the run in its phase, for a fix and a public `Continue`.
- **BREAKING** `cicada-actors`: the state schema of every flow type gains `output` and `failure` and the status
  `failed`, so its contract hash changes: a `ContractConflict` with nodes on older code. Decoding checks that only a
  done run has an output, that only a failed run (which always has one) or a cancelling run has a reason, and that a
  failed run has nothing armed. ADR 0080 partly supersedes ADR 0031 and ADR 0044.
- **BREAKING** `cicada-actors`: `FlowMsg` has the variant `Start`, so an exhaustive `match` on it needs an arm, and
  `FlowState` gains `reply: Option<ReplyRoute<FlowOutcome<Value>>>` and `replied: bool`, left out of the JSON when
  `None` and `false`. The message family and the state schema of every flow type change with them, in the same version
  as ADR 0080, so flow contracts break once. Decoding checks that only a run with a route has replied, and that a done,
  cancelled or failed run has an armed `Continue` only while its outcome is to be sent (ADR 0081).
- `cicada-actors`: when the main code and then the cleanup of a run fail, the main reason is cut first, so the
  `; cleanup: …` part of the 1,000-character reason stays visible.
- `cicada-examples`: the onboarding flow returns the provisioned workspace id as its output, and a step that fails on
  every attempt ends its run failed (`examples/tests/flow_onboarding.rs`, `examples/tests/flow_events.rs`).
- `cicada-actors`: the scheduler's ticks, runs and deliveries carry the correlation id of the turn that sends them, so
  a schedule's deliveries carry that of the message that last armed it (`Start`, or an `Update` with a schedule); a
  client's `Run` carries its own. They had none before.
- `cicada-containers`: the container actor's end and progress messages carry the turn's correlation id, as its polls
  already did: that of the message that last armed the poll (`Start`, or a later `Stop`, `Remove`, `Check` or `Start`).
  They had none before.

## 0.26.0 — 2026-11-29

`cicada_actors::ReplyRoute` gives a port one reply field for flow and actor callers, `ActorClient::changes` follows
actor change hints over Server-Sent Events, and `GET /stats` and `cicada stats` count failed outcomes. The menu bar
app `cicada-tray` is removed (ADR 0082).

**BREAKING**: 0.26.0 publishes no `cicada-tray`; a project that uses it stays on 0.25.0 or drops it.
`cicada_app::App::on_worker_ready`, `cicada_app::WorkerReady` and `cicada_app::App::type_names` are removed.
`cicada::store::StoreStats` and `cicada::api::StatsView` gain a `failed` field and become non-exhaustive. Replace
external struct literals with stats returned by `ActorSystem::stats` or `ActorClient::stats`. Read fields directly or
use `..` in matches.

### Added

- `cicada_actors::ReplyRoute<T>` lets a port declare one reply field for flow and actor callers (ADR 0079). A flow
  passes its `ReplyTo<T>` with `.into()`. An actor passes its address and can set a correlation id that stays with the
  route when the port replies in a later turn.
- `cicada-containers`: `NetworkSpec::isolated` keeps containers on an internal bridge from reaching the host and its
  published ports through that bridge. It requires Docker 28 (API 1.48). A host's own `ContainerRuntime` written
  before this change ignores the flag. Update it to honour isolation or return `Unsupported`.
- `ActorClient::changes(prefix)` follows actor change hints over Server-Sent Events with the client's configured
  headers and TLS settings. It yields changed addresses and resyncs, with typed opening and stream errors. A new
  subscription starts with a resync. The caller decides when to reconnect after a clean end or an error.
- `cicada`, `cicada-client`, `cicada-app`: `GET /stats` and `cicada stats` report the number of failed outcomes
  currently visible under the address prefix, using the visibility rules of `GET /outcomes`. The CLI table shows
  `-` when an older server omits the count.

### Removed

- **BREAKING**: `cicada-tray`, the macOS menu bar app (ADR 0074), with its example `menu-bar-worker`: 0.26.0 publishes
  no `cicada-tray` (ADR 0082). Stay on 0.25.0 to keep it, or run `cicada worker` as a process and control it with
  `cicada`.
- **BREAKING**: `cicada_app::App::on_worker_ready`, `cicada_app::WorkerReady` and `cicada_app::App::type_names`,
  published in 0.25.0 for the tray. Remove the calls; keep the list of types you pass to `App::host` yourself.
- The unreleased `cicada::runtime::Worker::end_grace` and `cicada_app::StopNow`, made for the tray, never ship.

## 0.25.0 — 2026-11-27

A placement member notices a second machine under its node id (ADR 0071): two machines started from a copied identity
folder write one node row in turn, so a member that finds another host name there sends no offers and reports
`Duplicate` to the pool, which marks the node with that host, alerts once and gives it no new places. A node can set the
host name it writes to its row (`NodeConfig::hostname`), and `NodeIdentity` locks its folder, so one machine runs one
process per identity. An offer can name a resource key, such as the Docker daemon's id that `RuntimeInfo::id` now
reports, and one live node holds a key (ADR 0072), so two nodes on one daemon count its places once. An operator changes
a live pool's silence and limits with `Configure` instead of deleting the pool. A full pool ignores a new node's offer
and sends one `full` notice per full period (ADR 0075) instead of refusing the offer for good. A host chooses its node
config once the run's types are known (`App::node_config_for`), and a new crate `cicada-tray` runs a worker over HTTP in
the host's process with its state and turns (ADR 0074; `App::type_names`, `App::on_worker_ready`). **BREAKING** for
placement pools: the contract of `cicada.placement` changes (two new messages, optional fields of the offer, the node
and the conflict mark, the state's `contested` and `full`, and the notice kind `full`), so hosts of 0.24.0 pools follow
Upgrading below; `NodeConfig`, `PlacementConflict`, `PlacementMsg`, `PlacementNode`, `PlacementState`,
`PlacementNoticeKind` and `Capacity` gain a field or a variant, and `PlacementNoticeKind` is `#[non_exhaustive]`. The
store schema, the HTTP API, the other actors' contracts and the guarantees are those of 0.24.0.

### Added

- `cicada-tray`: a portable model for a menu bar worker (ADR 0074). `Tray` builds a fresh `App` on each connect
  and runs its HTTP worker against a named context. It watches connection state, drains the worker on disconnect
  and shows its running turns and the last 50 finished turns, including turns abandoned without a confirmed commit.
- `cicada-app`: `App::type_names()` returns the hosted names in registration order, and `App::on_worker_ready`
  reports the settled grace period and cancel timeout once an HTTP worker starts.
- `cicada-app`: `App::node_config_for` chooses a host's node config from the types selected for `serve` or
  `worker`. Flags and environment variables still override the returned config. A worker over HTTP now checks its
  server URL before that call: a malformed one fails with `invalid server URL` or `the server URL must use http or
  https` instead of `the server is not ready: …`, still with exit code 1.
- `cicada`: `NodeConfig::hostname`, the host name a node writes to its row in the node table, such as a container's
  stable name; `None` (the default) keeps the machine's own, looked up once when the node is built. A set value is
  checked like `label` (not blank, no NUL, at most 200 characters) at the start. `ActorSystem::hostname()` returns the
  value the node writes; a machine renamed while the node runs keeps writing the old one. Covered by
  `a_configured_hostname_is_written_to_the_row_and_returned_by_the_node` and
  `a_blank_a_nul_or_a_too_long_hostname_fails_start`.
- `cicada-actors`: the duplicate check of `PlacementMember` (ADR 0071). Each round first reads the node's own row
  (`ActorSystem::node`); a host name there that is set and differs from `ActorSystem::hostname()` makes the round skip
  its probe and offer, send the pool `Duplicate { node, host }` and log an error, once for each other host name in a
  row; a round that finds no other host ends that run, so a later one is logged again. No host name of its own or in the
  row, or a failed read (a warning), checks nothing. A redeploy under a new host name trips nothing, as the old node
  removes its row when it stops. Covered by `crates/cicada-actors/tests/placement_duplicate.rs`.
- `cicada-actors`: the pool's `Duplicate { node, host }`, from anyone. For a live node it sets the conflict mark of
  ADR 0069 with the new optional `host` (and the node's own instance for a new mark, which the state's check now
  accepts only with a `host`), and a new mark is told `conflict` once. While its mark has a `host` the node gets no new
  places and keeps its holders. A mark set only by reports ends at the first turn one silence time after the last
  report; one set by offers and reports ends as an offer's mark, counted from the later of the two; going silent ends
  every mark. Nothing for a silent node; refused for good for an unknown node and a host out of bounds. Covered by
  `a_reported_duplicate_alerts_once_gives_no_new_places_and_ends_one_silence_time_after_the_last_report`,
  `a_report_and_a_conflicting_offer_share_one_mark` and
  `a_report_of_a_silent_node_changes_nothing_and_of_an_unknown_node_is_refused` in
  `crates/cicada-actors/tests/placement.rs`.
- `cicada-actors`: `NodeIdentity::load_or_create` first takes an exclusive OS lock on `placement-identity.lock` in its
  folder and keeps it while the identity or a clone of it lives; `PlacementMember` keeps the identity, so the lock
  lasts as long as the member. A second load fails with `InvalidIdentity::kind()` `IdentityErrorKind::Locked`; the
  other errors are `IdentityErrorKind::Invalid` (`#[non_exhaustive]`). Two processes starting at once on a missing file
  can no longer both write one. On a file system without locks, and in a read-only folder that holds the identity file
  but no lock file (it cannot be created), it logs a warning and goes on without one; a lock file that cannot be
  opened for writing is opened read-only and locked the same way. Covered by
  `a_second_load_fails_while_the_identity_lives_and_succeeds_after_all_are_dropped` and
  `a_read_only_folder_loads_the_identity_and_locks_a_read_only_lock_file`.
- `cicada-containers`: `RuntimeInfo::id`, the id of the runtime instance, and `RuntimeInfo::with_id`.
  `DockerRuntime::info` fills it from the `ID` of Docker's `/info` (empty: `None`), the same for every node on that
  daemon, in a second call next to `/version`; an error of either fails `info()`. `/info` gathers the daemon's whole
  state and can take seconds on a busy daemon, at every probe. The fake reports no id until `set_info` sets one. Covered
  by `runtime_info_takes_the_daemon_id_of_info_and_an_empty_one_is_none`,
  `info_answers_amd64_on_linux_until_a_test_sets_another_machine` and the E2E step
  `info_gives_linux_and_the_arch_the_cli_prints`.
- `cicada-actors`: resource keys in the placement pool (ADR 0072). `Capacity::resource(key)` makes the member send it
  as the new optional `resource` of `Offer` (1 through 200 characters without NUL; out of bounds the member sends no
  offer and warns, the pool refuses it for good), and the pool records it on the node (`PlacementNode::resource`). One
  live node holds a key: an offer whose key a different live node holds changes nothing for the offering node (a new
  node is not added, a known one keeps its last entry and goes silent if it keeps offering only that key). The pool
  lists the contest in the state's new `contested` (`PlacementContest { resource, node, at }`, one per key and offering
  node, `at` the store time of its last such offer, at most `maxNodes`; a new one past that is refused for good) and
  sends one `conflict` notice about the offering node when an entry is added; the check removes an entry one silence
  time after its `at` and now runs while a contest is listed, also without a live node. When the holder is silent or
  gone, the next offer of the key takes it. A decoded state with two live holders of one key is refused. Covered by
  the resource-key tests of `crates/cicada-actors/tests/placement.rs`,
  `a_capacity_with_a_resource_key_offers_it` and `tests/wire_formats.rs`.
- `cicada-actors`: the pool's `Configure { silence, max_nodes, max_waiting, max_holders }`, from anyone, each field
  optional (on the wire `silence` an ISO-8601 duration, `maxNodes`, `maxWaiting`, `maxHolders`): it changes the
  settings it names within the bounds of the create and keeps the others. A message without a setting (a misspelled
  name reads as absent), a value out of bounds, or a silence after which a node's or contest's silence would end past
  the last representable instant, is refused for good and changes nothing; a misspelled field next to a valid one is
  ignored. A limit below what the pool has removes nothing: the nodes, holders, waiting asks and contests stay, and new
  ones are refused or queued until the count is below it; a decoded state may now hold more than its limits, up to
  1,000 each. A larger `maxHolders` grants waiting asks in the same turn; a larger `maxNodes` admits a new node at its
  next offer. A new silence with a check armed arms the check at the new earliest end, due at once when that passed, so
  a shorter one marks the quiet nodes silent in the next turn; an equal one arms nothing. Recipe:
  `cicada send cicada.placement/runners --type Configure --payload '{"maxHolders": 8, "silence": "PT2M"}'`. Covered
  by the `Configure` tests of `crates/cicada-actors/tests/placement.rs`, the unit test
  `configured_replaces_the_given_settings_within_the_bounds_of_the_create` and `tests/wire_formats.rs`.

### Changed

- `cicada-actors`: a placement pool that knows `maxNodes` nodes or more ignores an offer of a node it does not know
  (ADR 0075) instead of refusing it for good, so a member past the limit no longer makes a dead letter at every
  interval. The turn commits and changes no entry. The pool keeps one mark in the state's new optional `full`
  (`PlacementFull { node, at }`: the node of the last ignored offer and its store time, written only while set) and
  sends the alert target one notice of the new kind `full` (`PlacementNoticeKind::Full`) about the first ignored node
  when the mark is set; later ignored offers, from any new node, only move it. The check removes the mark one silence
  time after its `at`, and an offer that adds a node (after `Configure` raised `maxNodes` or a `Gone` freed a slot)
  removes it at once, so a pool that fills up again alerts again. An ignored offer arms the check when none is armed;
  `armed` is now set while a node is live, a contest is listed or the pool is marked full, and a decoded state with a
  mark and no armed check is refused. The resource check of ADR 0072 comes first: a new node offering a held key is a
  contest with its `conflict` alert. A known node offers as before. `PlacementNoticeKind` becomes `#[non_exhaustive]`,
  so a later kind does not break hosts again; a host's `match` on it needs a wildcard arm once. During a rolling
  upgrade an alert target on an older node does not know `full` and fails that alert for good, and nothing else.
  Covered by the full-pool tests of `crates/cicada-actors/tests/placement.rs`, the unit test
  `a_decoded_full_mark_is_checked_and_keeps_the_check_armed` and `tests/wire_formats.rs`.

### Changed (breaking)

- The contract of `cicada.placement` changes: `PlacementMsg` gains `Duplicate` and `PlacementConflict` the optional
  `host`, so its hash differs from 0.24.0's. Rust code that matches `PlacementMsg` exhaustively gains `Duplicate`, and
  code that builds `PlacementConflict` gains `host: None`. `PlacementMsg` also gains `Configure`, which an exhaustive
  match gains too. The resource keys add the optional `resource` to `Offer` and to the node entry and the state field
  `contested`: code that builds or matches `PlacementMsg::Offer` without `..` or builds `PlacementNode` or
  `PlacementState` gains them (`resource: None`, `contested: vec![]`). The full mark adds the state field `full` (code
  that builds `PlacementState` gains `full: None`) and the notice kind `full`: a `match` on `PlacementNoticeKind`
  gains a wildcard arm, as the enum is now `#[non_exhaustive]`.
- `Capacity` gains the public field `resource`: a struct literal or a pattern without `..` no longer compiles; use
  `Capacity::new` and `Capacity::resource`.
- A state of a placement pool is now written with `contested` (`[]` when empty).
- `NodeConfig` gains the public field `hostname`: a struct literal without `..NodeConfig::default()` no longer
  compiles; add `hostname: None`.
- `NodeIdentity` no longer derives `Debug`, `PartialEq` and `Eq` but implements them: equality compares the node id
  and the instance, and the lock is left out. A second `load_or_create` of one folder in one process fails with
  `Locked` while the first identity lives: drop it first, such as in a test of a restart.

### Upgrading

- Hosts with placement pools on 0.24.0 follow "Changing a contract" in the operations guide for `cicada.placement`,
  whose type name is fixed, so in a maintenance window: stop every host of the type, delete its pools and then its
  registration, and start the new hosts, which create the pools again.
- A node that shares an identity folder with another process on the same machine, such as a rolling deploy's new
  container on a shared volume, fails to start with `Locked` until the old process stops.

## 0.24.0 — 2026-11-26

A placement pool (ADR 0067, ADR 0068), a new ready-made actor: nodes offer places with labels to a pool, a node that
stops offering is marked silent, with one notice, and work asks for a place with its needs and gets a node to pin its
actors to; a holder that is deleted frees its place; an operator drains a node and declares a silent node gone, whose
holders are told; a second machine under a live node's id is ignored and reported once (ADR 0069); a member offers a
node's places while its runtime answers, under an identity kept across restarts; operators drive it with `cicada send`.
Additive: a new ready-made actor with its own contract; the contracts of the other actors, the store schema, the HTTP
API and the guarantees are those of 0.23.1.

### Added

- `cicada-actors`: the placement pool `cicada.placement/<pool>` (`Placement`, `PlacementActor`, `PlacementMsg`,
  `PlacementState`, `PlacementNode`, `PlacementNodeStatus`, `PlacementAlerts`, `PlacementNotice`,
  `PlacementNoticeKind`, `InvalidPlacement`). The host creates each pool with `PlacementState::new(silence,
  max_nodes, max_waiting, max_holders)` (silence 1 second through 1 day, 1 through 1,000 nodes; the line and holder
  limits are asks, below). A member sends
  `PlacementMsg::offer(node, instance, labels, places)` at an interval shorter than the silence: up to 32 labels,
  sorted and kept once, and 0 through 1,000 places; each offer replaces the node's entry and records the store time of
  its turn as `heardAt`. The pool's own `Check`, armed at the earliest end of a live node's silence (its time in
  `armed`, its id in `armedId`; made due early, it arms itself again at the same time), marks a node not heard from for the silence as `silent`; each change is sent as a `PlacementNotice`
  (`silent` once per silence, `back` at the next offer) to the target of the last `Alerts`, in an `Alert` turn of its
  own, so a failing target fails only that alert. `Rearm` replaces a lost check at its time. Out-of-bounds messages, a new node
  past `maxNodes`, and a `Check` or `Alert` from another sender are refused for good. Its contract is in
  `docs/reference/contracts/cicada.placement.json`. Covered by `crates/cicada-actors/tests/placement.rs` and
  `tests/wire_formats.rs`.
- `cicada-actors`: asks in the placement pool (ADR 0068; `PlacementAnswer`, `PlacementAnswerKind`, `PlacementRefusal`,
  `PlacementHolder`, `PlacementAsk`). `PlacementMsg::ask(holder, needs, &target, message_type)` asks a place on a node
  with every one of up to 32 needs; the `PlacementAnswer` goes to the target in the ask's commit: `granted` with a
  grant number that only goes up and the node (the live node with every need and a free place that has the most free
  places, ties to the smaller node id), `queued`, or `refused` with `noNode` (no node of the pool has the needs),
  `lineFull` (the line holds `maxWaiting`, 0 through 1,000) or `poolFull` (a place fits, but the pool holds
  `maxHolders`, 1 through 1,000, and the line is full). An ask only silent or full nodes could meet, or one past the
  holder limit, waits in the line; after every message the pool grants waiting asks in line order, skipping those it
  cannot place now, and tells each in a `Notify` turn of its own; a grant whose answer never reached its holder is
  freed through the pool's watch on itself. `PlacementMsg::release(holder, grant)` frees a place only for the matching
  grant; `PlacementMsg::cancel(holder)` withdraws a waiting ask. A repeated ask is answered again with the first ask's
  grant, node and target. Fewer offered places or a silent node keep their holders. Covered by
  `crates/cicada-actors/tests/placement.rs` and `tests/wire_formats.rs`.
- `cicada-actors`: a deleted holder frees its place in the placement pool. The pool watches the target of each holder
  and waiting ask with `Turn::watch_existing`, from the commit that first records the ask, and unwatches a target
  that holds and waits for nothing at the end of the turn. When a target is deleted, before or after that commit, its
  one `Stopped` frees every place held for it, once, and takes its waiting asks out of the line; freed places go to the
  line as after a `Release`. So a holder need not release before it stops. A `Stopped` from a client, for the pool
  itself or for a target that holds nothing changes nothing; a `Failed` of a watched target's message costs the pool a
  turn and changes nothing. An ask whose target is the pool itself is refused for good. No new message or state field.
  Covered by `crates/cicada-actors/tests/placement.rs`.
- `cicada-actors`: drain and gone in the placement pool. `PlacementMsg::drain(node)` stops new places on a known node:
  it keeps its holders, renews its offers and can go silent and come back, an offer keeps the drain (the node field
  `draining`), and an ask only it could meet waits instead of being refused. `PlacementMsg::undrain(node)` clears it
  and grants the waiting asks that fit. `PlacementMsg::gone(node)` of a node whose status is `silent` removes it, frees
  its places and tells each of its holders a `PlacementAnswer` of the new kind `gone`, with its grant and node, in a
  `TellGone` turn of its own, so a target that is gone fails only its answer; a later `Release` of those grants frees
  nothing, waiting asks stay, and the node offering again is a new node. `Gone` of a live node, `Drain`, `Undrain` and
  `Gone` of an unknown node, and a `TellGone` from another sender are refused for good. A `gone` answer means the place
  is no longer counted; what ran there may still run. Covered by `crates/cicada-actors/tests/placement.rs` and
  `tests/wire_formats.rs`.
- `cicada-actors`: the conflict alert of the placement pool (ADR 0069; `PlacementConflict`). An offer whose instance
  differs from the recorded one while the node is `live` changes no entry field; its turn succeeds and sets the node
  field `conflict` to `{instance, at}`, the other instance and the store time of its turn. A new mark sends one
  `PlacementNotice` of the new kind `conflict` in an `Alert` turn of its own; later conflicting offers, from any other
  instance, only update the mark. The mark ends when the node goes `silent`, or when the recorded instance offers one
  silence time or more after the mark's time; a later conflict alerts again. A silent node's entry is taken over by the
  next offer, whatever its instance. A decoded `conflict` on a node that is not live, or naming the recorded instance,
  is refused. The pool only reports: two machines under one node id also share leases and the node row in the store,
  and a cloned disk with the identity copied looks like one machine. An instance drawn at each process start makes a
  restart within the silence time count as a conflict; the member's `NodeIdentity` keeps it (below). Covered by
  `crates/cicada-actors/tests/placement.rs` and `tests/wire_formats.rs`.
- `cicada-actors`: the placement member (`PlacementMember`, `MemberSettings`, `Capacity`, `NodeIdentity`,
  `InvalidIdentity`). `NodeIdentity::load_or_create(dir)` reads `dir/placement-identity.json`
  (`{"node": …, "instance": …}`), or creates the folder and the file with the node id `node-<16 hex digits>` and a
  random instance, written to a temporary file and renamed; a file that cannot be read or parsed is an
  `InvalidIdentity` and stays as it is, never a new identity. `node_id()` is the default for `NodeConfig::node_id`;
  `instance()` goes into each offer, so a restart is the same machine to the pool. `PlacementMember::new(pool,
  identity, settings, probe)` and `run(system, stop)`, run as an app task: a round at the start and then every
  `interval` (`MemberSettings`, 15 s; `with_interval` refuses zero) calls the host's probe; a `Capacity { labels,
  places }` sends an `Offer` with the node's own id (`ActorSystem::node_id`, so `--node-id` and `CICADA_NODE_ID` still
  win) and the identity's instance, `None` sends nothing, so the node goes silent at the pool. An offer out of bounds
  and a failed or refused send are logged and tried next round; `stop` ends `run`, also while a probe hangs. The
  rustdoc of `Offer::instance`, and so the pool's contract reference, says the instance is kept across restarts.
  Covered by `crates/cicada-actors/tests/placement_member.rs`.

## 0.23.1 — 2026-11-26

An `OrphanWatch` of `cicada-containers` reports the containers of a job that have no container actor, without removing
them. A collection of outputs that keeps failing, timeouts included, still ends, and `copy_out` reads at most
`CopyLimits::max_read` bytes. Additive: the contracts, wire formats, the store schema, the HTTP API and the guarantees
are those of 0.23.0.

### Added

- `cicada-containers`: `OrphanWatch<J: ContainerJob>`, which reports the containers of a job that have no container
  actor (left by a lost store, a test, an actor deleted by hand), outside actor turns.
  `OrphanWatch::new(runtime, prefix, settings, on_orphan)` takes the job's container prefix, `OrphanSettings`
  (`interval` 5 minutes) and a plain `Fn(&str)`; a zero interval fails with `InvalidOrphanWatch`. `run(system, stop)`
  watches until `stop` completes: each round lists the containers labelled with the prefix and reads the actor of
  `J::TYPE` keyed by the name without the prefix with `ActorSystem::get_actor`. A container whose actor is missing in
  two rounds in a row is an orphan: the watch logs a warning and calls `on_orphan` with its name once, and never
  removes it. What it reported is kept in memory, pruned to the listed names: a container whose actor appears is
  dropped, a removed one is forgotten, and after a restart each orphan is reported once more. A labelled name without
  the prefix, or without a valid key, is skipped with one warning. No error ends `run`: a failed `list` or actor read
  is logged and tried next round, and that round does not count. A host runs it as an `App::task`, one per Docker
  daemon. Limits: two stores on one daemon with the same prefix see each other's containers as orphans, so give each
  its own prefix; a container made before 0.22.1 carries no label and is never seen. Covered by the tests of
  `src/orphans/`.
- `cicada-containers`: a cap on what `copy_out` reads. `CopyLimits` gains `max_read`, the most content bytes of
  regular files one copy reads, kept and skipped alike (a skipped file's data passes through Docker's archive all the
  same); `CopyLimits::new` sets it to 4 × `max_bytes` (saturating), so 256 MiB for the default `Outputs`, and
  `with_max_read(bytes)` changes it. A zero `max_read` fails with `InvalidSpec`, as the other limits do. A regular file
  that would take the bytes read past it stops the copy before its data: the files before it are kept, and one last
  skipped entry for the path says `the rest was not read: over the read limit of N bytes`. Docker and the fake stop at
  the same entry. So a huge file in an output folder is no longer read in full on every try of a collection.
- `cicada-containers`: a collection that keeps failing still ends. A turn past the job's `MAX_TURN` commits nothing,
  so a copy that always takes too long used to be retried until the poll's retry policy gave up, and the end was never
  sent. Now a collecting step whose message failed 3 times, timeouts included, makes no copy, log read or progress
  read on its next try, and records and sends the pending end with `outputs.error` =
  `(no outputs: the collection failed 3 times; last: <the last error>)` and the counts of the files the store holds.
- `cicada-containers`: warnings when the output store keeps failing. While collecting, the errors in a row that reach
  `ContainerSettings::max_errors` log a warning as the end goes out without its outputs; while deleting stored
  outputs, a warning when the errors reach `max_errors`, once, and the deletion keeps trying (each retry before and
  after logs at `debug`).

### Changed

- `cicada-containers`: a file of an output folder past the read limit ends the copy there, so smaller files after a
  huge one are no longer kept: where 0.23.0 skipped the huge file and kept going, 0.23.1 keeps the files before it
  and reports the rest as not read. Raise the limit with `CopyLimits::with_max_read` to keep the old behaviour for
  folders with a few large files.

## 0.23.0 — 2026-11-25

A container job's program reports its progress through a file, and the container actor sends it to the owner as numbered
messages (ADR 0065). With an output store, the container actor keeps the rest of a container's log and its job's output
folder there at the end, in its own turns, and the end tells the owner what was stored and skipped (ADR 0066). With
`output_retention`, the actor deletes those outputs a set time after the container's removal. A breaking release:
`Start` and `EndTarget` gain `progressType`, `ContainerState` two progress fields, a `pending` end, the phase
`collecting` and `outputsUntil`, and `ContainerEnd` an optional `outputs`, so the contract hash of every container job
type, and of every owner type whose messages take a `ContainerEnded`, changes. Hosts on 0.22.x follow "Changing a
contract" in the operations guide for those types. The store schema, the HTTP API, the ready-made actors' contracts and
the guarantees are those of 0.22.1.

### Added

- `cicada-containers`: progress through a file. `ContainerMsg::Start` and `EndTarget` take an optional `progressType`
  (not empty, at most 200 characters, no NUL, as `messageType`; one out of bounds is refused for good), kept from the
  first `Start` as the end's target is; `ContainerMsg::start_with_progress(target, message_type, progress_type)` builds
  it. With it, the actor sets `CICADA_PROGRESS_FILE` to the job's new `ContainerJob::PROGRESS_FILE` (default
  `/tmp/cicada-progress`) in the spec, after the job's `spec`, which cannot change or hide it; a path that is relative,
  has a `..` part or names no file ends the container `failed` with the kind `notStarted` before anything is made. The
  actor reads the file with `copy_out` (at most 64 KiB, one file) at each poll of the running container and once in the
  turn that records an end for which it ran (`exited`, `failed` with `runtimeEnded` or `outOfMemory`, `stopped`,
  `timedOut`), and when its text changed sends `ContainerProgress { key, seq, text }` to the end's target as
  `progressType`, with `seq` counting from 1 and the end's retry policy. The text is lossy UTF-8 with NUL replaced by
  U+FFFD, sent as it is; an empty text only after one that was not. The last progress goes in the end's commit, before
  the end, but a retried progress can arrive after a later one or after the end: drop a progress whose `seq` is not
  above the last one handled. Best effort: a missing file, one over 64 KiB or not a regular file, and a failed read send
  nothing and are not runtime errors; a send the target's registry refuses is not retried, still moves `seq` on and
  does not hold up the end. The program writes the file to a temporary name and renames it into place; `copy_out`
  cannot see a tmpfs, so with a read-only root and a tmpfs on `/tmp` set `PROGRESS_FILE` on a volume. The state keeps
  `progressSeq` and `progressHash` (the SHA-256 of the last text sent); `sha2` is no longer optional in the crate.
  Covered by the progress tests in `crates/cicada-containers/tests/actor.rs`.
- `cicada-containers`: outputs at the end (ADR 0066). `ContainerActor::with_store(Arc<dyn OutputStore>)` gives the
  actor a store, and `ContainerJob::outputs(&request) -> Option<Outputs>` (default `None`) names a folder with its
  limits (`Outputs::new(path)`: 1000 entries and 64 MiB, the `CopyLimits` of `copy_out`). With a store, an end the
  container ran for (`exited`, `failed` with `runtimeEnded` or `outOfMemory`, `stopped`, `timedOut`) is first held in
  the state's new `pending` in the new phase `Collecting`, with `end` still empty, so a saved end still means a sent
  end. The next polls store the rest of the log with the guarded append (at most 20 pages of 500 lines per turn, an
  immediate next poll while more is left; next to a `LogArchiver` of the same store each line is stored once), then one
  turn copies the folder out and puts each file into the store. The poll that finishes reads the last progress, records
  the end with `outputs: OutputsReport { stored, bytes, skipped, firstSkipped, error }` (the first 10 skipped as
  `SkippedFile { path, reason }`, which gains serde and `JsonSchema`; a file the store refuses is skipped with its
  reason), sets `Ended` and sends it. Without an outputs folder only the log is stored and the counts are 0. A runtime
  or store error a retry can cure counts as a runtime error and backs off; at `max_errors` in a row the end goes out with
  its outcome and `error: "(no outputs: …)"`; a bad outputs path (`InvalidSpec`), a missing `copy_out` (`Unsupported`)
  and a gone container (`Conflict`) end the collection at once with the error; a missing `logs_since` skips the log. A
  `Start` during the collection changes nothing: the end goes to the first target when it finishes; a `Stop` stops
  nothing more; a `Remove` removes the container after the end is sent. Ends the container did not run for, actors
  without a store and ends saved by 0.22 never collect and carry no `outputs`. Memory per collecting container is at most
  its byte limit, and the copy runs in one turn under the job's `MAX_TURN`. Covered by
  `crates/cicada-containers/tests/outputs.rs`.
- `cicada-containers`: the store's input rules are tighter (from the review of the output store): a container name
  over 200 characters and a control character (NUL included) in a path give `Invalid` in `check_container_name`,
  `clean_output_path`, `MemoryOutputStore` and `check_output_store`; the rustdoc of `OutputStore` warns that a store on a
  case-insensitive file system must keep `Job` and `job` apart.
- `cicada-containers`: output retention. `ContainerSettings::output_retention: Option<Duration>` (default `None`: kept
  until the host deletes them). With a store and a retention, the step that removes the container saves
  `outputsUntil`, now plus the retention capped at the largest instant, in the state and arms a poll then; that poll
  calls `OutputStore::remove` with the container's name and clears it. The container is removed from the runtime first,
  so no `LogArchiver` stores it again. The saved time decides: a retention changed or unset later does not move it, and
  zero deletes in the poll after the removal. `Unavailable` and `Other` are tried again with the backoff up to
  `max_backoff`, without limit; `Invalid`, and an actor without a store at the due time, clear `outputsUntil` with a
  warning. While it is set, a removed container has work left, so `Check` re-arms a lost poll at the saved time. The
  actor's own record stays. An actor deleted before the due time leaves its outputs in the store: call
  `OutputStore::remove` then. Covered by the retention tests in `crates/cicada-containers/tests/outputs.rs`.

### Changed

- **BREAKING** for container job types: their contract changes ("Changing a contract"), as `Start` and `EndTarget`
  gain `progressType` and the state gains `progressSeq` and `progressHash`. Rust code that builds or matches
  `ContainerMsg::Start` or `EndTarget` gains the field `progress_type`, and code that builds `ContainerState` by its
  fields gains `progress_seq` and `progress_hash`. A target type's contract changes only when it adds a variant that
  takes a `ContainerProgress`.
- **BREAKING** for container job types, the same contract change: the state gains `pending` and the phase
  `collecting`, and `ContainerEnd` the optional `outputs`, written only when there is one. `ContainerEnd` is not
  `#[non_exhaustive]`: Rust code that builds it gains `outputs: None`; code that matches `Phase` exhaustively gains
  `Collecting`, and code that builds `ContainerState` by its fields gains `pending: None`. An owner's message family
  that takes `ContainerEnded` changes its contract too, as the end's schema gains `outputs`.
- **BREAKING** for container job types, the same contract change: the state gains `outputsUntil`, set only in the phase
  `removed`; a state saved by 0.22 has none, and its outputs are not deleted. Code that builds `ContainerState` by its
  fields gains `outputs_until: None`.
- `cicada-containers`: `check_container_name` and `clean_output_path` refuse what they took before: a name over 200
  characters and a path with a control character. A host's own store that uses them refuses them too.

### Upgrading

- Hosts on 0.22.x with container job types follow "Changing a contract" in the operations guide for each of them: a
  versioned type name for new runs while the old actors finish, or a maintenance window (stop every host of the type,
  delete its actors and then its registration, start the new hosts). Send `Remove` to a container actor before
  deleting it, or its container stays. Add `progress_type: None` to every `ContainerMsg::Start` and `EndTarget`
  literal, such as in a host's tests, and `outputs: None` to every `ContainerEnd` literal.
- Do not roll a node back to 0.22 while a container actor with a store is in the phase `collecting`: 0.22 cannot read
  that state.

## 0.22.1 — 2026-11-25

A host keeps a container's log and output files in its own `OutputStore` of `cicada-containers`, with one guarded write
for lines and cursor and a conformance check to test it, and a `LogArchiver` follows its containers' logs into it.
Additive: the contracts, wire formats, the store schema, the HTTP API and the guarantees are those of 0.22.0.

### Added

- `cicada-containers`: `OutputStore`, an async trait a host implements to keep a container's outputs outside it, keyed
  by container name and used as `Arc<dyn OutputStore>`: `log_end` (the stored `LogCursor`, `None` when nothing is
  stored, and the number of stored lines, as `LogEnd`), `append_logs(container, after, page)`, `read_logs(container,
  from, limit)` (up to `limit` lines from the 0-based line number `from`, each a `StoredLine` with its number),
  `put_file` (a `CopyFile`, replacing one at the same path), `files` (`StoredFile { path, size, mode }` in path
  order), `read_file` and `remove` (lines, cursor and files; nothing is `Ok`). `append_logs` stores a page's lines and
  its `next` cursor in one write, and only when the stored cursor equals `after`; otherwise it fails with `Conflict`
  and stores nothing, so a writer that crashed after a write resumes from `log_end` without a repeated or lost line,
  and two writers cannot interleave. An empty page stores its cursor alone. After `remove` a container starts afresh.
  Errors are `OutputError { kind, message }` with `OutputErrorKind::{Invalid, Conflict, Unavailable, Other}`;
  `is_retryable` is true only for `Unavailable`. Every method checks its input first with the new public
  `check_container_name` (the container actor's rule: a letter or digit first, then only `A-Za-z0-9_.-`) and
  `clean_output_path` (the rule of `copy_out`: absolute, no `..` part, not `/`; empty and `.` parts dropped, so `/a`,
  `//a` and `/./a` are one file), and fails with `Invalid` before it touches anything. Behind `testing`:
  `MemoryOutputStore`, an in-memory store whose clones share their outputs, and `check_output_store(&store)`, an async
  conformance check that runs every rule against any store under container names of its own and panics naming the
  rule it broke; it cannot prove that a write is all or nothing after a crash, or that the guard holds under writers
  in parallel. Covered by the tests of `src/outputs/` (the check passes on the memory store and fails on four broken
  ones).
- `cicada-containers`: `LogLine` and `LogStream` have serde: `{"time": "<RFC 3339>", "stream": "out" | "err", "text"}`.
- `cicada-containers`: `LogArchiver`, which follows the log of every container of a container job and keeps it in an
  `OutputStore`, outside actor turns. `LogArchiver::new(runtime, store, prefix, settings)` takes the job's container
  prefix and `ArchiveSettings` (`interval` 2 s, `page_lines` 500, `max_parallel` 16 reads at once); a `page_lines`
  outside 1 to `LOG_PAGE_MAX` fails with `InvalidArchive`. `run(stop)` archives until `stop` completes: each round
  lists the containers labelled with the prefix and starts a read for each one not drained and not still being read,
  without waiting for them, so a slow log holds up only itself. A read appends each page of `logs_since` from the
  stored cursor with the guarded `append_logs`, so every line is stored once and in order, also after a restart and
  with two archivers on one store; an ended container is drained once and then skipped. No error ends `run`: a log
  that is `Unsupported` is drained and logged once, a container gone during its read is dropped, a store's `Invalid`
  skips the container, a store's `Conflict` reads the cursor again, and every other error, and a failed `list`, is
  tried again in a later round, with a wait that doubles from the fifth failure in a row, at most 60 s. A host runs it
  as an `App::task` or spawns it, one per Docker daemon. Limits: a container made before the label is not archived,
  and lines a container writes after the last read are lost when it is removed before the next round. Logging goes
  through `tracing`, a new dependency of the crate, and `tokio` is no longer optional. Covered by the tests of
  `src/archive/`.
- `cicada-containers`: the container actor puts the label `PREFIX_LABEL` (`cicada.container.prefix`) with its
  settings' prefix on every container it creates, after the job's `spec`, which cannot drop or change it. Covered by
  `the_actor_labels_its_containers_with_its_prefix_after_the_job_spec` in `tests/actor.rs`.

## 0.22.0 — 2026-11-25

A turn can watch an actor that must exist (ADR 0063): `Turn::watch_existing` tells the watcher at once when the actor is
already gone, so a pool that gives a place to a run and watches it frees the place also when the run went before its
turn. `DockerRuntime::connect()` of `cicada-containers` finds Docker through the Docker CLI's context, so it works on a
Mac with OrbStack, Colima or Docker Desktop and no `/var/run/docker.sock`. A container job sets its actor's turn limit,
so a slow image pull fits one turn without raising the node's default. `App::task` ties a host's background task to its
node (ADR 0064): an early end of the task stops the node with an error, so a supervisor restarts it. A container whose
log can never be read (Docker's log driver `none`) gives `Unsupported`, so a log follower stops, and the container actor
ends it without retries. **BREAKING**: the public `WatchChange` and `WatchChangeView` gain a field. The HTTP field is
optional and every older request and fixture keeps its bytes. No store schema, actor contract, contract hash or
guarantee changes.

### Added

- `Turn::watch_existing(target)`: one actor (a typed ref, an address or its text). The commit checks the target where
  it applies the watches, in the order of the calls and before the turn's deletes and creates. When the actor is
  there, a plain watch, as `Turn::watch` sets it. When it is not, the watcher gets one `Stopped` of it in the same
  transaction, with the cause `deleted` and `by` null, as for a delete from outside a turn, the turn's message as
  `causedBy` and the absent actor as sender, numbered with the commit's other notifications; the pair holds no watch
  then, an older one included, and a later create of that address is not watched. A delete in the same turn writes
  its own `Stopped`; an actor created in the same turn is not there yet and gives a `Stopped` (use `watch` there).
  Two calls for one absent actor give one `Stopped`. A type prefix or `*` is `TurnError::Invalid`, as is a family
  without `Failed` and `Stopped`. A delete by another node is seen exactly once: on PostgreSQL the commit locks the
  target's row with its other rows and "there" means that lock found it; SQLite and the in-memory store check inside
  their write lock. Covered by `crates/cicada/src/tests/conformance/watch_existing.rs` on every backend (with a race
  of a delete against the commit), `crates/cicada/tests/watch_existing.rs` (the pool case) and
  `a_watch_existing_of_an_absent_actor_over_http_writes_the_stopped_of_a_local_commit` in
  `crates/cicada-client/tests/remote_worker.rs`.
- `existing` on a watch change of `POST /leases/complete` (`WatchChangeView`), `true` for `watch_existing`, absent or
  false otherwise and left out when false. With a type target, every type or `set: false` the report is invalid
  (`400`). Portable fixtures: a valid body with `existing`, an `existing: false` input, and both refusals at
  conversion. `docs/openapi.json` has the field.
- `cicada-containers`: `ContainerJob::MAX_TURN: Option<Duration>`, `None` by default, is the `Actor::MAX_TURN` of
  `ContainerActor<J>`: it wins over the node's default turn limit and over `--max-turn` / `CICADA_MAX_TURN`, and
  `None` keeps the node's default. Set it above the create step (a pull of a missing image, the create, the folders and
  copies in) and the settings' `stop_grace`, which each run inside one turn. Zero is refused when the type is
  registered. A step past it ends `failed` (`timeout`), not counted as a runtime error; the poll's retry policy runs
  it again (7 attempts, 1 to 32 s), and a container the cut-off step made is found, not made twice. Not part of the
  contract. Covered by `the_actors_turn_limit_is_the_jobs` in `src/actor/mod.rs` and the three turn-limit tests of
  `tests/actor.rs`.
- `cicada-app`: `App::task(name, f)` and the public `Stopping` (`Clone`, `async fn wait`, `fn is_set`), ADR 0064. In
  `serve` and `worker` on the store, `f` gets the node's `ActorSystem` and a `Stopping` once every `on_start` function
  has finished, in the order of the calls, and is polled once before `serve` writes `Listening on`. A task that
  returns `Ok`, returns `Err` or panics before the stop stops the node in good order and fails the command (exit code
  1) with `task <name> ended before the stop: <error>`. At a stop (a signal, an early end, a failed write of
  `Listening on` or a failed HTTP server), `Stopping` is set when the node's stop begins; the tasks share the node's
  `shutdown_grace_period`, and a task still running at its end is aborted with a warning naming it. `serve` keeps
  answering, with `/ready` at 503, until the node and the tasks have stopped; the store closes after both, so a stop's
  worst case is unchanged. An error or panic after the stop is a warning and leaves exit code 0. Two tasks with one
  name refuse `serve` and `worker` (exit code 2, `two tasks named <name>`); a worker over HTTP refuses an `App` with a
  task as with `on_start` (exit code 2), and the `worker` help names both (`docs/reference/cli.md`). Covered by
  `crates/cicada-app/tests/tasks.rs`, `tests/task_logs.rs` and
  `on_start_and_a_task_are_refused_over_http_before_any_request` in `tests/worker_http.rs`.

### Changed

- `cicada-containers`: `DockerRuntime::connect()` finds the daemon as the `docker` CLI does, in this order:
  `DOCKER_HOST`; else the context `DOCKER_CONTEXT` names (not empty), even when the local socket exists, with
  `default` meaning the local socket; else `/var/run/docker.sock` when it exists; else the `currentContext` of
  `config.json` in `DOCKER_CONFIG`, else `$HOME/.docker` (none, `default` or no `config.json`: the local socket, as
  before). A context's endpoint is `Endpoints.docker.Host` of `contexts/meta/<sha256 of its name>/meta.json`, and is
  connected as `connect_to` connects it; `docker_config(dir)` does not steer it. A server with its socket keeps it,
  whatever `config.json` names. A context that cannot be read (no meta file, no docker endpoint, broken JSON, no config
  folder) or used (`SkipTLSVerify`, TLS files under `contexts/tls`, or a scheme other than `unix`, `tcp` and `http`,
  such as `ssh`) fails with `Other`, naming the context and whether its name came from `DOCKER_CONTEXT` or
  `currentContext`; it never falls back to the socket or plain `tcp`: set `DOCKER_HOST` or use `connect_to`. A context
  whose unix socket is missing fails with the retryable `DaemonUnavailable`, naming the context and the endpoint.
  Covered by the unit tests in `src/docker/context.rs` and `src/docker/mod.rs`; the E2E class of
  `e2e/tests/suite/container_docker.rs` now connects with `connect()` alone.
- `cicada-containers`: `logs` and `logs_since` of a container whose log the runtime can never read fail with
  `Unsupported`, no longer `Other`, so a follower can tell "stop, there will never be logs" from a passing daemon
  error (Factory issue 0021). `DockerRuntime` maps Docker's 501 to a log read ("configured logging driver does not
  support reading", log driver `none`) to `Unsupported` with Docker's message; every other error keeps its kind. The
  0.21.0 notes and the rustdoc of `logs_since` and `DockerRuntime` promised `Other` for this case: a caller that
  matched `Other` there now matches `Unsupported`. `ErrorKind::Unsupported` now also means "cannot do it for this
  container". The container actor records an end at once with `(no logs: …)` when its log read is `Unsupported`,
  without counting an error or retrying the read; other kinds keep the count. The fake scripts such a container with
  `fail_always(Method::Logs, ErrorKind::Unsupported)` (or `Method::LogsSince`). Covered by the unit test in
  `src/docker/map.rs`, the actor tests in `tests/actor.rs` and the E2E step
  `a_log_driver_none_is_unsupported_created_and_after_it_ran`.

### Changed (breaking)

- `WatchChange` and `WatchChangeView` have the new public field `existing`: a struct literal or an exhaustive
  destructuring of them no longer compiles; add `existing: false`. A store commit refuses a `WatchChange` with
  `existing` on a type, every type or without `set` as `StoreError::Invalid`.

### Upgrading

- Upgrade every HTTP server before a worker runs a turn that calls `watch_existing`: a 0.21 server refuses the field
  `existing` as unknown, and the turn's report is refused. A 0.21 worker keeps working against an upgraded server.

## 0.21.1 — 2026-11-25

A container runtime of `cicada-containers` reports its processor kind and operating system, which also shows that it
answers, and `DockerRuntime` pulls a private image with the machine's `docker login`. Additive: the contracts, wire
formats, the store schema, the HTTP API and the guarantees are those of 0.21.0.

### Added

- `cicada-containers`: `ContainerRuntime::info()` returns a `RuntimeInfo` with `arch` and `os` in the spelling of image
  platforms (`amd64`, `arm64`, `arm`; `linux`), for a host that says it is here only while its runtime answers and
  picks the runs that fit the machine. It changes nothing and is safe to repeat; a runtime that cannot be reached
  fails with the retryable `DaemonUnavailable`. `RuntimeInfo` is `#[non_exhaustive]` with public fields and
  `RuntimeInfo::new(arch, os)`. The method has a default that fails with `Unsupported`, so a runtime written outside
  this repo compiles unchanged. `DockerRuntime` asks `GET /version` and gives its `Arch` and `Os` as they are (no
  variant: `arm` does not say `v6` or `v7`); a missing or empty one is `Other`. It has no time limit of its own
  (bollard's 120 s apply; wrap the call in `tokio::time::timeout` for a faster answer), and an answering but unhealthy
  Docker (a 5xx, such as an engine that is starting, or a Docker below the API floor) fails with `Other`: a liveness
  check treats every error but `Unsupported` as "not here this round". The fake answers `amd64` on `linux` until
  `set_info(RuntimeInfo)`; `Call::Info` and `Method::Info` record and script the call. Covered by the unit tests in
  `src/fake.rs`, `src/docker/map.rs` and `src/docker/mod.rs`, and by `info_gives_linux_and_the_arch_the_cli_prints`
  in `e2e/tests/suite/container_docker.rs`.
- `cicada-containers`: `DockerRuntime::create` pulls a missing image with the machine's `docker login`, read as the
  Docker CLI reads it, so a private image no longer has to be on the machine first. At each pull it reads
  `config.json` from the folder set with the new `DockerRuntime::docker_config(dir)`, else `DOCKER_CONFIG`, else
  `$HOME/.docker`, and takes the credentials for the image's registry from the helper `credHelpers` names, else the
  `credsStore` helper (`docker-credential-<name> get`, killed after 10 s), else the `auths` entry. A missing or broken
  file, a registry without an entry or a failing helper gives a pull without credentials, so a public image still
  works. The message of a failed pull ends with where its credentials came from or why there were none (such as
  `(no credentials for registry.example.com)`), never with a credential or a helper's output; the error kinds stay
  as they were. Adds `base64` 0.22 to the `docker` feature (already in the tree through bollard). Covered by the unit
  tests in `src/docker/auth.rs` and `src/docker/mod.rs`, and by
  `a_private_image_is_pulled_with_the_login_of_config_json` in `e2e/tests/suite/container_docker.rs`, against a
  `registry:2` with basic auth.

## 0.21.0 — 2026-11-24

The fake and the Docker backend of `cicada-containers` give the same answers, so a host's tests on `FakeRuntime`
predict Docker, a host can follow a container's log in pages while it runs, it can copy a run's files out of a
container within limits, and it can make writable folders in a container before start; a container job gives its
container folders and files before start, and a time limit per request; a `failed` container end says why in a
machine-readable `kind`; and a node on PostgreSQL warns at start when its pool is smaller than its concurrency plus 4.
A breaking release (ADR 0062): `ContainerEnd` gains the public field `kind`, so the contract
hash of every container job type, and of every target type whose messages take a `ContainerEnded`, changes. Hosts on
0.20.x follow "Changing a contract" in the operations guide for those types. The store schema, the HTTP API, the
ready-made actors' contracts and the guarantees are those of 0.20.8.

### Added

- `cicada-containers`: `ContainerRuntime::logs_since(name, cursor, max_lines)` reads a container's log in pages, for a
  host that follows a run's output and keeps it outside the container; call it outside actor turns. A `LogPage` holds
  up to `max_lines` `LogLine`s (`time`, `stream`: `LogStream::Out` or `Err`, and `text` as lossy UTF-8 without the
  newline) and `next`, the `LogCursor` to call again with; `None` reads from the first line. Paging to the end gives
  every line once, in log order, also when several lines share a second or are out of time order within one; a page
  with fewer than `max_lines` lines has read everything there is now, and an empty page keeps the cursor. `LogCursor`
  is opaque: written and read as a string by `Display`, `FromStr` and serde, with a string JSON schema; its form is
  kept across 0.21 patches and a string that is not a cursor is `InvalidSpec`. `max_lines` outside 1 to
  `LOG_PAGE_MAX` (1000) is `InvalidSpec` before any read; a missing container is `Conflict`, a created one gives an
  empty page, and a log Docker cannot read (log driver `none`) is `Other`. The method has a default that fails with
  `Unsupported`, so a runtime written outside this repo compiles unchanged. Docker reads with timestamps from the cursor's
  second and drops lines stamped before it whatever its filter let through; limits: a line stamped before the
  cursor's second but written after the cursor is missed, each read scans the log from that second (poll every few
  seconds), rotation of that second shifts the cursor, a line over 16 KiB comes back in parts, and a cursor after
  January 2038 is `Other`. The fake's `push_log(name, LogLine)` adds timed lines; `set_logs` now gives `Out` lines at
  the Unix epoch, which `logs` and `logs_since` both read; `Call::LogsSince` and `Method::LogsSince` record and script
  the call. Covered by the unit tests in `src/logs.rs`, `src/fake.rs` and `src/docker/map.rs`, and by
  `ContainerDockerTest` in `e2e/tests/suite/container_docker.rs`.
- `cicada-containers`: `ContainerRuntime::copy_out(name, path, limits)` copies the regular files at or below `path`
  out of a created, running or ended container (until `remove`), for a host that collects a run's artifacts after it
  ended or reads a progress file while it runs. It returns a `CopyOut`: `files`, each a whole `CopyFile` with its
  absolute path, contents and permission bits (ready for `copy_in` of another container), and `skipped`, each a
  `SkippedFile { path, reason }`. `CopyLimits::new(max_files, max_bytes)` bounds memory whatever the folder holds: a
  file larger than the bytes left is skipped with its size and the copy goes on; once `files` and `skipped` hold
  `max_files` entries, the next entry stops the copy with one last skipped entry for `path` ("the rest was not
  read"). No link is followed: symbolic and hard links, devices and pipes, and entries outside `path` are skipped with
  a reason. A relative path, a `..` part, `/` or a zero limit is `InvalidSpec` before any call; a missing container
  is `Conflict`, a missing path an empty result. Files written to a tmpfs are gone once the container ended. The three
  types are `non_exhaustive` with constructors; the method has a default that fails with `Unsupported`, so a runtime
  written outside this repo compiles unchanged. Docker's archive is read as a stream and a skipped file's data is
  passed over, not held; an error during the stream fails the whole call. The fake's `put_file(name, CopyFile)` adds
  a file its program "wrote", and the fake walks a folder in Docker's order; `Call::CopyOut` and `Method::CopyOut`
  record and script the call. Covered by the unit tests in `src/copy.rs`, `src/fake.rs` and `src/docker/archive.rs`,
  and by `ContainerDockerTest` in `e2e/tests/suite/container_docker.rs`.
- `cicada-containers`: `ContainerRuntime::make_dirs(name, dirs)` makes empty folders in a created container before
  start, so a program that does not run as root can write there. `CopyDir { path, mode }` (`non_exhaustive`;
  `CopyDir::new(path)` gives mode 0o755) names each folder. Only what is missing is made: a missing named folder with
  its mode, each missing parent with 0o755; an existing folder or parent is left exactly as it is, owner and mode
  included, also when named with another mode. A named folder gets its own mode also when it is a parent of another
  named one, in any order; one path named twice with one mode is made once. A symbolic link at a named path or a parent
  (`/var/run -> /run`) counts as the folder it points to, and a folder below it is made at the target; the walk of one
  folder follows at most 8 links (`Conflict` beyond), and Docker resolves a chain itself, so it counts as one link
  there, while a link loop fails with `Other` from Docker. Before any write: a file, or a link to anything but a
  folder, at a named path or a parent is `Conflict`, as is a container that is not `Created`; a mode above 0o7777, one
  path with two modes, and every path `copy_in` refuses (a mount target, at or below a tmpfs, on a read-only mount, on
  the read-only root) are `InvalidSpec`. The method has a default that fails with `Unsupported`, so a runtime written
  outside this repo compiles unchanged. Docker asks its archive stat for each part of the path from the root and
  uploads a tar of only the missing folders, owned by uid and gid 0, so `/tmp` keeps 1777 and an image's folder keeps
  its owner. The fake keeps the folders it makes; `Call::MakeDirs` and `Method::MakeDirs` record and script the call.
  Covered by the unit tests in `src/dirs.rs`, `src/fake.rs` and `src/docker/map.rs`, and by `ContainerDockerTest` in
  `e2e/tests/suite/container_docker.rs`.
- `cicada-containers`: `ContainerJob::inputs(name, request) -> Result<Inputs, String>` gives the folders and files of
  a container: `Inputs { dirs: Vec<CopyDir>, files: Vec<CopyFile> }` (`non_exhaustive`, `Default`, exported from the
  crate root). The default gives none, so a job compiles unchanged. Like `spec`, it is sync, built at each create and
  never stored, so secret files never reach the store. The container actor now puts the inputs in between create and
  start: it makes the folders (`make_dirs`) and then writes the files (`copy_in`), so a file can go into a fresh
  folder; a container that an earlier step started is adopted without them (see Changed), and one still `Created`
  gets them again. The container ends `failed` with the kind `notStarted` before anything is made for an `Err` from
  `inputs`, a path the shared path rule refuses, and a file at a folder's path or above it (dirs `/a/b`, file `/a`;
  `/out/.` and `/out` are one path), as writing it would replace the folder. It ends so too for `InvalidSpec` from
  `make_dirs` or `copy_in`, `Conflict` while a new inspect still finds the container `Created`, and `Unsupported` from
  `make_dirs` (a runtime without it); the created container stays until `Remove`. Any other error, `Other` and a
  container removed before the copies too, counts and backs off, and the next poll puts the inputs in again. Covered
  by the unit tests of the check in `src/actor/mod.rs` and by `tests/actor.rs`.
- `cicada-containers`: `ContainerEnd::kind: Option<FailureKind>` says why a container ended `failed`:
  `FailureKind::NotStarted` (its key, spec, image, start or inputs were refused, or a runtime call it needs is
  unsupported), `OutOfMemory` (the runtime reported `Failed` with the reason `OUT_OF_MEMORY`), `RuntimeEnded` (another
  failure the runtime reported for a started container, such as a dead one), `Missing` (a started container was
  gone) and `RuntimeErrors` (the settings' maximum errors in a row). Every new `failed` end has one and no other end
  has one; on the wire it is `kind`, camelCase (`notStarted`, …), written as `null` like `code`. A `failed` end saved
  before 0.21.0 decodes with no kind, as none is guessed from its reason; decoding an end, in the state or in a
  `ContainerEnded`, refuses a `kind` on an end that is not `failed`. `FailureKind` is `non_exhaustive`. Covered by the
  unit tests in `src/actor/wire.rs` and by `tests/actor.rs`.
- `cicada-containers`: `ContainerJob::timeout(&self, request, settings: Option<Duration>) -> Option<Duration>` gives
  each request its time limit; the default returns `settings`, the settings' `timeout`, so a job compiles unchanged,
  and `None` is no limit. It is asked once, at the start, and the deadline is saved then and never moves. Covered by
  `tests/actor.rs`.
- `cicada-containers`: `OUT_OF_MEMORY` ("out of memory"), the exact reason of `ContainerStatus::Failed` for a
  container killed for lack of memory; the Docker backend uses it, and another runtime must too for the actor to
  report `outOfMemory`. Docker's reason text does not change. Covered by the unit test of `map::status_of`.
- `cicada-containers`: `ErrorKind::Unsupported`, for a call the runtime does not implement: the trait's default
  `logs_since`, `copy_out` and `make_dirs` return it. `ErrorKind` is `non_exhaustive`, so this is additive; it is not
  retryable. The container actor ends a container at once only on `Unsupported` from `make_dirs`; `Other` (on Docker,
  any daemon 500) backs off and retries like any runtime error. Covered by the unit tests in `src/error.rs` and
  `src/fake.rs`, and by `tests/actor.rs`.
- ADR 0062: a failure kind on the container end.

### Changed

- `cicada-containers`: the container actor's create step begins with `inspect`. A container past `Created`, which an
  earlier step started before its commit was lost, is adopted: saved as started with a fresh deadline, counted from
  the adoption, without calling `spec`, `inputs`, `create`, the copies or `start`, so a job's refusal now never ends a
  running container as `notStarted`. A missing or `Created` container goes through the step as before. Without inputs
  the runtime calls are `inspect`, `create` and `start`. Covered by `tests/actor.rs`.
- `cicada-containers`: a start refused with `InvalidSpec` ends the container `failed` as `notStarted` in the poll that
  tried it, without reading logs, as a refused `create` does; in 0.20.8 it was retried at every poll until
  `max_errors` and ended "the runtime failed N times in a row". A start refused with another kind, such as `Other`, is
  a change too: on Docker such a container then shows as `Failed`, so the next poll adopts it and ends it
  `runtimeEnded`, where 0.20.8 retried the start; a passing daemon error on start now ends the job. Covered by
  `tests/actor.rs`.
- `cicada-containers`: a deadline past the largest instant is capped at `MAX_INSTANT`; it used to be dropped, which
  meant no limit. Covered by `tests/actor.rs`.
- `cicada`: a node that hosts at least one type and starts on PostgreSQL with a pool smaller than its concurrency
  plus 4 logs one `tracing` warning that names the pool, the concurrency, the number it needs and the settings to
  change (`PostgresOptions::max_pool_size` or `--store-pool-size` / `CICADA_STORE_POOL_SIZE`, and
  `NodeConfig::concurrency` or `--concurrency` / `CICADA_CONCURRENCY`), and starts as before. Too small a pool can
  starve lease renewals under load, and a turn whose renewal comes too late is lost. Only at start; SQLite, the
  in-memory store and nodes without types never warn; nodes, or a local `Worker`, that share one `Store` are each
  checked alone, not summed. In `cicada-app` the default pool never warns; a smaller `--store-pool-size` is kept
  and warns. Covered by the unit test of `pool_warning` in `runtime/system.rs` and by
  `a_node_warns_at_start_when_its_pool_is_smaller_than_its_concurrency_plus_4` in `src/tests/postgres/runtime.rs`.

### Changed (breaking)

- `cicada-containers`: `ContainerEnd` has the new public field `kind`: a struct literal or an exhaustive
  destructuring of it no longer compiles; add `kind: None`, or the kind of a `failed` end. The end is in a container
  actor's state and in its end message, so the contract hash of every container job type, and of every target type
  whose messages take a `ContainerEnded`, changes, and a node refuses the old hash.

### Fixed

- `cicada-containers`: one path rule for `copy_in` on every runtime. Both now refuse with `InvalidSpec`, before any
  write, a path equal to the target of a volume or bind mount, with a writable or a read-only root (a file cannot
  replace a mount point: the fake wrote one at `/work`, and Docker uploaded one at a read-only bind's target and
  failed late with `Other`), and a path at or below a tmpfs with no deeper volume or bind mount, on any root (with a
  writable root both wrote it, and Docker then hid it under the tmpfs mounted at start). The fake now also refuses
  `/` and drops empty and `.` parts as Docker does, so `/work/./a` and `/work/a` are one file. Covered by the unit
  tests in `src/paths.rs`, `src/fake.rs` and `src/docker/map.rs`, and by `ContainerDockerTest` in
  `e2e/tests/suite/container_docker.rs`.
- `cicada-containers`: the `Swept` of a Docker `sweep` names only what this sweep removed or skipped. A container
  that was already gone or was being removed by another caller (Docker's 404 or 409) was counted as removed; now it is
  in no list, as a network or volume that was already gone was. A volume's 409 (in use) stays a skip. Covered by the
  unit test of `map::gone`.
- `cicada-containers`: a Docker `list` leaves out a container whose state Docker does not report, as it leaves out
  one removed since the listing, instead of failing the whole call with `Other`. `inspect`, `start`, `copy_in` and
  `stop` of that name still fail with `Other`. Covered by the unit test of `map::summary`.

### Upgrading

- Hosts on 0.20.x with container job types or end targets follow "Changing a contract" in the operations guide for
  each of them: a versioned type name for new runs while the old actors finish, or a maintenance window (stop every
  host of the type, delete its actors and then its registration, start the new hosts). Send `Remove` to a container
  actor before deleting it, or its container stays. Add `kind` to every `ContainerEnd` literal, such as in a host's
  tests.
- A host that told failures apart by the reason text can match `kind` instead; an end saved before 0.21.0 has none.

## 0.20.8 — 2026-11-24

A ready-made permit pool in `cicada-actors`, which caps how many jobs hold a permit at once, and a ready-made job
graph, which runs a graph of jobs given as data. Additive: the existing actor contracts, wire formats, the store schema
and the guarantees are those of 0.20.7.

### Added

- `cicada-actors`: the permit pool (ADR 0058), `PermitsActor` under the fixed type name `cicada.permits`, one actor per
  pool (`Permits::named(pool)`), with no settings. `PermitsState::new(capacity, max_waiting)`, each 0 through 1,000,
  is given at the create; a capacity of 0 pauses the pool. `Acquire { request, to, messageType }` (helper
  `PermitsMsg::acquire(request, &holder, "Permit")`) asks one permit for a request ID and is answered in its own
  commit with a `PermitNotice` (`{"pool", "request", "kind", "grant"}`): `granted` with a grant number that only goes
  up, `queued` in FIFO order, or `refused` when the queue is full, which records nothing; so a gone target records
  nothing either. A repeated `Acquire` answers the same grant, or `queued` with its place kept, to the first target.
  `Release { request, grant }` frees a permit only for its current grant number; `Cancel` only leaves the queue;
  `Resize { capacity }` grants to the queue on a growth and revokes nothing on a shrink; `Audit` sends every request in
  the books a `check`, but none to a holder not yet told of its grant, and frees nothing. A grant made by a release, cancel, resize or freed permit, and each `check`, is
  sent by the pool's own `Notify` in a turn of its own, so a holder that is gone fails only its own notice; the pool
  watches itself, and a grant notice that failed before it ever reached its holder frees that permit and grants the
  next request. Bad input (a capacity above 1,000, a request ID or message type out of bounds, a target or type the send
  refuses) is refused for good with the state unchanged. Its contract is checked against
  `docs/reference/contracts/cicada.permits.json`. Covered by `crates/cicada-actors/tests/permits.rs`, the unit tests in
  `src/permits.rs` and `tests/wire_formats.rs`.
- ADR 0058: a ready-made permit pool.
- `cicada-actors`: the job graph (ADR 0059), `JobGraphActor` under the fixed type name `cicada.job-graph`, one actor per
  run (`JobGraph::named(run)`), with no settings. The graph is the state, given at the create:
  `JobGraphState::new(jobs, max_in_flight, &report_to, report_type)`, each job a `Job::new(name, &target,
  message_type, input)` with `.with_needs([...])`. The constructor and the decoder refuse a cycle (named by a job of
  it), a need that names no job, is repeated or names the job itself, a repeated name, no jobs or more than 100, a name
  that is not 1–64 ASCII letters, digits, `-`, `_` or `.`, a message or report type out of bounds, an input over 16 KiB
  or 32 levels, and an in-flight limit outside 1–100; so a bad graph never becomes a run. `Start` starts every ready
  job in graph order while fewer than `maxInFlight` run, each with a new attempt numbered per job from 1; a second
  `Start` changes nothing. Each job message, a `JobStart { run, job, attempt, input }` sent as the job's message type
  to its target, goes in a `Dispatch` turn of the run's own, so a gone target, a type not registered or a type that
  does not take the message fails only that attempt (`the job message was not sent (<cause>): <error>`) and the run
  goes on. A worker reports `Result { job, attempt, outcome, output, reason }` (helpers `JobGraphMsg::succeeded(&start,
  output)` and `JobGraphMsg::failed(&start, reason)`); only a result for a running job's current attempt is taken, any
  other is refused for good, the state unchanged, and the sender is not checked. A failed job skips every waiting job
  that needs it, directly or through others, in the commit of its failure: each becomes `skipped`, without an attempt.
  The `Dispatch` turn that sends a job message also watches the job's target, and the run unwatches a target once none
  of its running jobs has it: a `Failed` the store wrote about the job message of a running job's current attempt
  ends that job `failed` (`the job message failed at the worker (<cause>): <error>`), and a `Stopped` about the target
  ends every running job dispatched to it (`the worker went away (<cause>)`); other failures of the target and
  notifications a client sent change nothing. A job message, and the failure of its `Dispatch`, count only while the
  job is `running`, and ready jobs start after every change of a job's status. The run cannot see work the worker
  handed on, a worker that lost its outside work without failing the job message, stopping or reporting, or a later
  message of the worker that fails; a target must stay until its job reports, and a result whose turn is rescheduled
  can be overtaken by a `Stopped` of its worker. When no job runs and none can start the run ends `succeeded` when
  every job succeeded, else `failed` when a job failed, else `cancelled`, and sends its
  `JobGraphEnd { run, status, jobs }` to the report target in a turn of its own; anyone may send `Report` again, so a
  report target treats a repeated report for the same run as one. The decoder also refuses a skipped job with an
  attempt or without a failed, skipped or cancelled need, a waiting job with such a need, and an ended run whose
  status does not follow its jobs. Its contract is checked
  against `docs/reference/contracts/cicada.job-graph.json`. Covered by `crates/cicada-actors/tests/job_graph.rs`, the
  unit tests in `src/job_graph.rs` and `tests/wire_formats.rs`.
- ADR 0059: a ready-made job graph.
- `cicada-actors`: cancel in the job graph (ADR 0060). `Cancel { job }` cancels one job, or every job when `job` is
  absent: a waiting job becomes `cancelled`, and so does a running one, whose attempt ends with outcome `cancelled` and
  reason `cancelled`; its target is unwatched unless another running job has it. Ended and skipped jobs and an ended
  run are left alone, so a repeated `Cancel` changes nothing; an unknown job name is refused for good, the state
  unchanged. In its commit the cancelled job's dependents are skipped, ready jobs start in the freed slots and the run
  may end: `cancelled` when no job failed, else `failed`. A job may name a cancel message type,
  `Job::with_cancel_type("CancelBuild")` (field `cancelType`, 1–200 characters without NUL, checked by the constructor
  and the decoder): a cancelled job whose job message was sent is told by the run's own `SendCancel` in a later turn,
  which sends `JobCancel { run, job, attempt }` as that type to the job's target with the shared retry policy, so a
  gone worker fails only that message. A worker's family takes it as e.g. `CancelBuild(JobCancel)`, and may get it
  before the `JobStart` of the same attempt. A job without a cancel type, or not yet dispatched, is not told, and a
  late result of a cancelled job is refused. The state keeps an attempt's outcome as `AttemptOutcome` (`succeeded`,
  `failed` or `cancelled`); a worker's `Result` keeps `JobOutcome`, so it cannot report `cancelled`. The decoder also
  refuses a cancelled job whose last attempt is open or did not end `cancelled`. The end report's contract does not
  change. Covered by `crates/cicada-actors/tests/job_graph.rs`, the unit tests in `src/job_graph.rs` and
  `tests/wire_formats.rs`.
- ADR 0060: cancel and skipped dependents in the job graph; skipped dependents, the end status, the watch on each
  target and what it cannot see; `Cancel` and the cancel message type.
- `cicada-actors`: retry in the job graph (ADR 0061). `Retry { job }` puts one `failed` or `cancelled` job back to
  `waiting`, its output cleared and its attempts kept; in the same commit every `skipped` job waits again and the skips
  are computed anew, so only the dependents skipped because of that job come back, an ended run goes back to
  `running` with no end time, and ready jobs start, the retried one with the next attempt number. A `Retry` is
  refused for good, the state unchanged, for an unknown job, a job that is not `failed` or `cancelled`, a job with a
  `failed`, `skipped` or `cancelled` need ("retry its need first"), and when the attempt number or the count of ends
  is at its largest; there is no cap on retries (the 20 kept attempts stay the bound). A result or failure of a
  replaced attempt is refused or ignored by the existing attempt checks, and a `SendCancel` of a replaced attempt
  still tells its worker. The state counts the run's ends (`ends`, absent: 0; 1 or more once ended), and
  `JobGraphEnd` carries `end`, the number of that end: a report sent again repeats it, a retried run's next end has a
  higher one, and an end reopened before its `Report` ran is never reported, so a report target keeps the report
  with the highest `end` per run. The end report's `reason` of a job is its last attempt's only when that attempt's
  outcome is the job's status, so a retried job cancelled before it started again has none. The decoder lets a
  `waiting` or `cancelled` job keep a last attempt that ended `failed` or `cancelled`, and refuses an ended run with
  `ends` 0. Covered by `crates/cicada-actors/tests/job_graph.rs`, the unit tests in `src/job_graph.rs` and
  `tests/wire_formats.rs`.
- ADR 0061: retry in the job graph, and the end number of its report.

## 0.20.7 — 2026-11-24

A new optional crate, `cicada-containers`, for applications that run containers, with a Docker backend and a
reconciled container actor. The existing crates, actor contracts, wire formats, the store schema and the guarantees are
those of 0.20.6.

### Added

- `cicada-containers` (ADR 0056): the `ContainerRuntime` trait, usable as `Arc<dyn ContainerRuntime>`, with `create`,
  `copy_in`, `start`, `inspect`, `logs`, `stop`, `remove`, `list`, `ensure_network`, `ensure_volume` and `sweep`. Every
  call is safe to repeat: a container is found by its name, `start` never runs an ended container again, and `stop` and
  `remove` of a missing one are `Ok`. `ContainerSpec` keeps secret environment apart (its `Debug` shows only the
  names) and has hardening fields that are off by default. `ContainerStatus` tells a program's exit (`Exited`) from
  the runtime's failure (`Failed`), and `ContainerError` has one `ErrorKind`, of which only `DaemonUnavailable` is
  retryable. The feature `testing` adds `FakeRuntime`, an in-memory runtime without timers that scripts exits, logs
  and failures and records every call. No other crate of the workspace depends on it, which the gate checks. Covered
  by the unit tests of the crate.
- `cicada-containers` feature `docker`: `DockerRuntime::connect()`, the `ContainerRuntime` over the Docker Engine API
  (bollard, without TLS). It reads `DOCKER_HOST` (`unix://`, `tcp://`, `http://`) or uses the local socket, agrees the
  API version on the first call and needs Docker 25 or later. `DockerRuntime::connect_to(host)` takes such a host
  directly, such as the endpoint of the current Docker CLI context, which the backend does not read itself. Containers are found by their exact name, never an ID
  prefix; `create` pulls a missing image (`ImageNotFound` when the registry has none) and keeps an existing container
  even when its image is gone; `copy_in` with a read-only root writes only below a volume or bind mount. The spec's
  limits and hardening map onto Docker's create call (a memory limit allows no swap), and secret environment goes
  only into its body and never into an error message. bollard logs request bodies at `debug` under the target
  `bollard`: keep that target at `info`. Covered by unit tests and the E2E class `ContainerDockerTest`.
- `FakeRuntime::copy_in` also refuses a path with a `..` part and a path on a read-only mount, as Docker does, and
  `CopyFile`'s `Debug` shows its path, mode and length, not its contents.
- ADR 0056: a layer for an external resource that two consumers need may live in an optional crate of this
  workspace; it supersedes in part ADR 0011.
- `cicada-containers`: the container actor (ADR 0057), `ContainerActor::new(job, runtime, settings)`, one actor per
  container under the type name of a host's `ContainerJob`, whose `spec` builds the `ContainerSpec` from a typed
  request in the state at each create, so secrets never reach the store. `Start { to, messageType }`, `Stop` and
  `Remove` only set the goal; one armed `Poll` at a time takes one step toward it, and `Check` brings back a lost one.
  The container's name is the settings' prefix plus the actor's key, so a step that runs again finds it. A container
  ends once, `exited`, `failed`, `timedOut` or `stopped`, with the tail of its logs; the end is saved and sent to the
  target as `ContainerEnded` (`{"key", "end"}`) in the commit that records it, before any removal, and an end the
  target's type refuses is saved as `undelivered`. Runtime errors back off and never fail a turn; at `max_errors` in a
  row a container ends `failed`. Logs and reasons are stored without NUL and bounded. The crate now depends on
  `cicada`. Covered by the tests in `crates/cicada-containers/tests/actor.rs`, with a test job's contract in its
  `tests/contracts`.
- ADR 0057: a reconciled container actor; placement stays with the host.

## 0.20.6 — 2026-11-23

A security update of the dependencies. The libraries' behaviour, public signatures, actor contracts, wire formats, the
store schema and the guarantees are those of 0.20.5.

### Security

- `Cargo.lock` is updated with `cargo update`, which fixes every RustSec advisory with a fixed version: `rustls`
  (RUSTSEC-2026-0346, 0347, 0348, 0349), `rustls-webpki` (RUSTSEC-2026-0382), `webpki-root-certs` (RUSTSEC-2026-0383),
  `libsqlite3-sys` through `sqlx` (RUSTSEC-2026-0459, the C SQLite CVE-2026-119375), `tokio` (RUSTSEC-2026-0386),
  `ctutils` (RUSTSEC-2026-0385) and `url` through `reqwest` (RUSTSEC-2026-0592). This covers the repository's tests, the
  sample service, the E2E images and the `cicada` binary; a project that uses Cicada resolves its own versions, so run
  `cargo update` there too.
- With the `sqlite` feature, `cicada` now needs `sqlx` 0.9.1 and `libsqlite3-sys` 0.39 or later (a new optional
  dependency, `>=0.39`, not used directly), so a consumer cannot resolve the SQLite with the CVE. The upper bound is
  the one `sqlx` sets. A project whose other crates hold `libsqlite3-sys` below 0.39 now gets a resolution
  error. The `postgres` feature does not build it.
- `chrono` is unmaintained (RUSTSEC-2026-0543) and has no fixed version. It stays for now: it is in the public API and
  a dependency of `sqlx`. `deny.toml` accepts that one advisory with its reason.

### Changed

- The full gate checks `Cargo.lock` against the RustSec advisory database with `cargo deny check advisories` (check
  `advisories`). Full gate runs now need `cargo-deny` 0.20.2 (`cargo install cargo-deny --locked --version 0.20.2`)
  and network access, as the database is fetched each run; without either the check fails. The manual Linux
  workflow installs it.
- `schemars` 1.2.3 is the new floor. The contract texts that `GET /types` serves, and `docs/openapi.json`, change key
  order only; the contract hashes are the same.

## 0.20.5 — 2026-11-17

A documentation correction. Only a doc comment changes: the libraries' behaviour, public signatures, actor contracts,
wire formats, the store schema and the guarantees are those of 0.20.4.

### Changed

- The rustdoc of `ActorSystem::nodes` no longer says the node view is for display only. It is for observability,
  including node-down alerts (`NodeDownMonitor` reads it through `NodeSnapshotSource`). The node table grants no
  authority to claim, move or fence actors; leases decide who runs what.

## 0.20.4 — 2026-11-17

The sample also hosts the ready-made heartbeat watch. Only the sample service changes: the libraries, actor contracts,
wire formats, the store schema and the guarantees are those of 0.20.3.

### Added

- The shared sample catalog hosts `HeartbeatWatchActor` as `cicada.heartbeat-watch`, so both `cicada-sample-service`
  and `cicada-sample-executor` (and the image) register it under `--types all` or its exact name; `none` leaves it
  out. Neither creates a watch, sends a `Beat` or arms a timer at start: a caller creates
  `cicada.heartbeat-watch/<name>` with its silence, target and alarm, makes sure the target exists, and sends `Beat`
  to begin a round. Its contract is the ready-made one, pinned in `sample-service/tests/contracts` and
  `tests/contract-texts.json`. The sample still does not host `NodeDownMonitor`, and an HTTP worker gains no node
  heartbeat. Covered in `sample-service/tests/sample_service.rs`.

## 0.20.3 — 2026-11-16

A stock Rust HTTP worker of the sample, for interop tests of other worker ports. Only the sample service changes: the
libraries, actor contracts, wire formats, the store schema and the guarantees are those of 0.20.2.

### Added

- `cicada-sample-executor`, a second binary of `cicada-sample-service` and of its image (`Sample::executor`): the
  sample's types, routes, `API_TOKEN` and variables with App's whole command line, but no `on_start` hook, so
  `cicada-sample-executor worker --server <url> --types <names>` runs the sample's types over HTTP (ADR 0042). It
  creates no singletons and no dead-letter watch in any mode: a node of `cicada-sample-service`, or an API caller,
  supplies those a workload needs. The client token is `CICADA_TOKEN` (or `--token`); `API_TOKEN` only protects a
  served API. An explicit `--server` wins over the image's `CICADA_STORE`. In the image, override the entry point
  with `/usr/local/bin/cicada-sample-executor` and turn the HTTP health check off (`--no-healthcheck`); the default
  entry point stays `cicada-sample-service serve`. `cargo run -p cicada-sample-service` still runs the node
  (`default-run`). Covered in `sample-service/tests/sample_service.rs` and the E2E class `SampleExecutorTest`.

### Changed

- The sample's E2E actors (`e2e.slow`, `e2e.counter`, `e2e.recorder`) and its `EffectLog` record `Turn::node_id`,
  the claim owner that ran the turn: a node's id, or a worker's id over HTTP. Their constructors and
  `Catalog::new`/`with_fakes` keep their node-id argument but ignore it. `--node-id` now works for the sample and wins
  over `CICADA_NODE_ID`; before, a differing flag failed the start. The sample no longer sets `node_config`.

## 0.20.2 — 2026-11-16

Node-down alerts (ADR 0054): an optional ready-made monitor that reads the node table and publishes one `NodeDown`
through a topic for each node row it sees silent for two minutes. Additive: existing actor contracts, the node table,
the store schema, the heartbeat and the guarantees are those of 0.20.1.

### Added

- `cicada_actors::node_down`: the singleton `NodeDownMonitor` (`cicada.node-down/_`) with `NodeDownMonitorActor<S>`,
  which reads a `NodeSnapshotSource`. `ActorSystem` is one: `nodes()`, then `now()` as the sample time; a system built
  on the same store and never started reads without a row or heartbeat of its own. Hosts create the topic and the
  monitor (`NodeDownMonitorState::new(topic)`) explicitly, unpinned, and send `Rearm`; nothing starts it by itself.
- Every ten seconds a guarded self `Poll` reads the source within five seconds. A row whose `lastSeen` is 120 seconds
  or more before the sample time is dead, the node view's threshold. Each dead row whose `startedAt` and `lastSeen`
  are not yet in `alerted` publishes one `NodeDown { node, startedAt, lastSeen, detectedAt, hostname?, cicadaVersion?,
  label? }` as a `TopicMsg::Publish`, in the same commit as its watermark and the next poll, so a row dead at the first
  sample alerts too, a newer heartbeat or a new row alerts again, and competing hosts or a replayed turn publish an
  observed pair once. Absent and alive rows leave `alerted` without any recovery message. Subscribers declare
  `NodeDown(cicada_actors::NodeDown)`.
- A failed, slow, invalid or oversized read (more than 1000 rows) publishes nothing, keeps `alerted`, records only
  `lastProblem` (`unavailable`, `timeout`, `invalid`, `tooManyNodes`) and polls on: the turn succeeds, so a watch is
  not told. One bad row refuses the whole sample. A topic that is gone fails the poll for good (`commit`) with nothing
  kept; repair the topic and send `Rearm`, which keeps `alerted`.
- Its contract is `docs/reference/contracts/cicada.node-down.json`. Example 22, `examples/src/node_down.rs`: a bounded
  pager subscribed to the topic, watching the monitor for `Failed` and `Stopped`, with `lastProblem` read separately
  and a repair. Both consumer skills route to the example and the contract.
- Limits: a sampled observation, not proof of a machine failure. Rows removed by a clean stop or the daily pruning
  before a read leave no trace, a heartbeat can race an alert, workers have no row, flapping nodes alert on each
  episode without a rate limit, and the node read includes every running turn. Never use an alert to move, claim or
  fence work.

## 0.20.1 — 2026-11-16

Example 21, a pinned process run (ADR 0053): a worked actor and host that start, observe and stop a local child
process on the node the actor is pinned to. An application example only: library APIs, wire formats, contract hashes,
store schema and guarantees are those of 0.20.0.

### Added

- `cicada_examples::pinned_process`: a `Run` actor per never-reused key keeps the desired intent (`Idle`, `Run`,
  `Stop`) and the observed status; a `ProcessHost`, built before the `ActorSystem` and given to `RunActor`, keeps the
  child handles. `create_run` creates a run pinned to the host's stable node id and checks the stored pin. The host
  has a fresh epoch per process start; a turn on another node id or epoch acts on no process and marks a run that was
  not terminal `NeedsReconciliation`, which is absorbing. At most 32 host slots, each reserved before spawning, start
  their child at most once and are kept, with terminal tombstones, for the host's life: a turn replayed after a lost
  commit finds the slot instead of spawning again, and `Stop` before `Start` reserves a terminal slot. A `pump` sends
  the latest observation of each slot as an ordinary message with a stable id per run and revision, retried every
  second with a five-second bound. `reconcile` refreshes the node's runs at startup; `ProcessHost::shutdown` closes
  admission, stops and reaps every child and waits for delivery within a bound, and reports what it could not
  confirm; `run_host` runs a host's work with the pump attached and then always shuts down in order (host cleanup,
  system, pump, store), an error included, which it still returns. No PID adoption, automatic restart, process groups or exactly-once spawn; an abrupt host death may leave an
  orphan.
- `OsBackend` and `child_main`: the real adapter runs only the example executable's inert child mode, with no shell,
  and waits for every exit after a kill. The demo host `examples/examples/pinned_process.rs` takes a SQLite file, a
  node id and an explicit `--new-run KEY`, cleans up through `run_host` also when an error ends it, and exits with a
  failure when its cleanup is not confirmed.
- Tests: `examples/tests/pinned_process.rs` on virtual time with a fake backend (repeats, races, capacity, stale
  observations, a lost commit replayed through a `TurnSource` wrapper, a lost `Stop` commit, uncertain sends,
  deletion, a new host epoch and shutdown) and `examples/tests/pinned_process_os.rs`, real children on Linux and
  macOS only. Both consumer skills route to the example.

## 0.20.0 — 2026-11-16

Pinned actors (ADR 0052): an actor may be pinned at creation to one claim owner, a node's `node_id` or a worker's
`worker_id`, and only that owner runs its turns. A breaking release: public structs gain fields, and store schema 8 is
not safe with running 0.19 nodes on the store, which must be stopped before the first 0.20 node opens it. The HTTP
fields are optional and old request and fixture bytes are unchanged. Guarantee S8 is qualified: progress needs an
eligible executor that keeps polling the type. No actor contract or contract hash changes.

### Added

- `CreateOptions { pinned_to: Option<NodeId> }` (`cicada::CreateOptions`, also in the prelude), default unpinned, with
  `CreateOptions::new().pinned_to(id)`. A pin is at most 200 characters with no NUL, like a claim owner; it need not
  name a node row, a started node or a known worker.
- Options variants that keep the existing calls unpinned: `ActorSystem::create_with`, `create_actor_with` and
  `create_actor_checked_with` (options before the check); `Turn::create_with`, `create_child_with`, `create_raw_with`
  and `create_child_raw_with`; `ActorClient::create_with` and `create_actor_with`. A pin beyond its bounds is
  `OpError::Invalid` before anything else, `TurnError::Invalid` at the turn's call, and `400` over HTTP.
- `Turn::node_id()`: the claim owner running the turn, a node's `NodeConfig::node_id` or a worker's
  `WorkerConfig::worker_id`, never the id of the server a worker leases through. Pin a child to the executor with
  `CreateOptions::new().pinned_to(turn.node_id().clone())`; children never inherit a pin.
- Claims and next-due reads of every store (memory, SQLite, PostgreSQL) admit an actor only when it is unpinned or
  pinned to the claim owner, before the claim's limit and before any change to it: a pinned actor whose owner is
  away keeps its messages pending with no new attempt, lost claim, failure or reassignment, and does not wake other
  nodes' dispatch loops. `ActorSystem::lease_turns` filters by the requesting worker's id, not the server's; the
  worker needs no node row.
- `pinnedTo` on the HTTP create body (`PUT /actors/{type}/{key}`) and on a returned create of `POST /leases/complete`
  (`ActorCreateView`), optional, absent or null for none and left out when none; `pinnedTo` on actor views (`GET
  /actors/{type}/{key}`, the state listing), `null` when unpinned. `ActorSnapshot` and `ActorRecord` gain `pinned_to`.
  A create answers only `address` and `created`: read the actor to see the pin it has.
- `cicada create actor --pinned-to ID`; `PINNED-TO` in the wide actor table after `PARENT`, `pinnedTo` in `describe
  actor` and JSON, and a `Pinned to` fact on the TUI's actor screen. The mailbox listing shows what a pinned actor's
  messages wait for.
- Portable fixtures: a valid pinned returned create, a `pinnedTo: null` input, and pins refused at decode (blank, not
  a string) and at conversion (too long, NUL), with the coverage label `TurnEffectsView.creates(pinned)`. Every older
  case keeps its bytes.

### Changed (breaking)

- `ActorCreate`, `ActorRecord`, `ActorSnapshot`, `CreateActorRequest`, `ActorCreateView` and `ActorView` have a new
  public field: a struct literal or an exhaustive destructuring of them no longer compiles; add `pinned_to: None`.
- An existing actor keeps its pin on a repeated create, whatever the new create asks; delete it to choose another.
  Creates of one address in one turn or one commit must agree on their pin as on being a child (`None` against
  `Some` included): `TurnError::Invalid` at the call, `StoreError::Invalid` for a commit.
- Store schema version 8 adds the nullable column `actors.pinned_to` and the partial index `actors_pinned_due` on
  SQLite and PostgreSQL; every existing actor is unpinned. Not additive in effect: a running 0.19 node keeps claiming
  pinned actors whatever their pin, and a 0.19 binary refuses the migrated store.

### Upgrading

- Stop every 0.19 node and worker that opens the store directly before the first 0.20 node migrates it; do not mix
  old and new direct-store nodes. Upgrade every HTTP server before a client or worker sends `pinnedTo`: a 0.19 server
  refuses the field as unknown. A 0.19 worker over HTTP keeps working against an upgraded server, which enforces the
  pins on its leases, but cannot create pinned actors.
- A pin names a routing identity, not an authenticated machine. Give each node or worker that owns pinned actors a
  stable id that is unique among live executors (`--node-id`, `CICADA_NODE_ID`, `WorkerConfig::worker_id`): a random
  id after a restart leaves the old pins waiting, and two executors with one id may run the same actor on different
  machines, one at a time. A pinned actor whose owner never comes back waits forever: find it with `get actor` or the
  state listing, look at its `mailbox`, and delete it, then create it again with another pin if it should run.

## 0.19.4 — 2026-11-16

A review mode for the `actor-design` skill: it checks an existing actor design or implementation and saves a report
of grounded findings. Library APIs, wire formats, contract hashes, store schema, guarantees and the skill archive's
layout are those of 0.19.3.

### Added

- Review mode in `skills/actor-design/SKILL.md`, chosen when the user explicitly asks to review an existing design
  or codebase; a new system still gets the nine-step interview, an unclear request one question, and a combined
  request the review first. A review runs four phases (scope and evidence, reconstruct, check, report) without
  waiting for confirmation after each. It keeps the consumer's code revision, the resolved Cicada source and the
  skill versions apart, reads only (it runs no consumer builds, tests or scripts), draws the actors, messages, watches
  and selected stories from evidence before judging, and tags each claim as observed, documented, inferred or
  unknown. It checks seven areas against the resolved design guide and reports findings with an id (R-001 and on),
  a priority by impact, evidence, a counterexample trace, the smallest useful correction and a check; missing
  requirements become open questions and documented tradeoffs that meet them stay accepted. The report goes to
  `docs/design/actors-review.md` by default, beside and never into the design document; it resumes a report of the
  same system and scope, marks findings stale when the evidence changes, keeps ids, history and the user's notes, and
  resolves a finding only with new evidence. It never fixes code.

### Changed

- The `cicada` skill's description and introduction name both modes of `actor-design`.

## 0.19.3 — 2026-11-16

A second consumer skill, `actor-design` (ADR 0051), that works out an actor design with the user step by step and
saves it with Mermaid diagrams, shipped beside `cicada` in the plugin and the release archive. Library APIs, wire
formats, contract hashes, store schema and guarantees are those of 0.19.2.

### Added

- `skills/actor-design/SKILL.md` and `assets/design-template.md`: a method for designing a consumer system with
  actors. It follows the nine steps of the resolved source's design guide, asks at most three questions at a time from
  concrete stories, shows each step's written result and drawing and waits for the user's confirmation before the
  next step, unless the user explicitly delegates choices, which it records with their reasons. It saves the design
  in `docs/design/actors.md` of the consumer's repository by default (a path the user or the repository names wins),
  never overwrites another design, and resumes from the saved Progress. It uses the sibling skill's resolver and
  routes to the design guide of the resolved source, falling back to an older source's core design section; it never
  implements, commits or deploys. In the plugin it is `/cicada:actor-design`.
- The release archive `cicada-skill-vX.Y.Z.tar.gz` holds both skill folders, `cicada/` and `actor-design/`, each with
  the same `SOURCE.json` (format 2). A tag's `scripts/skill-archive-format` selects the format; a tag without it and
  without `skills/actor-design` still packages the single-skill layout, byte for byte as before.

### Changed

- The `cicada` skill names `actor-design` for design work and keeps building, testing and operating.
- `scripts/release-check.sh` requires format 2 and the version of `skills/actor-design/SKILL.md`; `gate.py release`
  takes the archive layout from the pinned commit and checks every `SOURCE.json` and every packaged file against it.

## 0.19.2 — 2026-11-16

A guide to designing with actors (ADR 0050), `docs/guide/design.md`, and its worked example: a websocket session whose
durable output any host can serve. Library APIs, wire formats, contract hashes, store schema and guarantees are those
of 0.19.1.

### Added

- `docs/guide/design.md` explains actor design from problem to design: actors and identities, protocols,
  coordination and time, recovery, outside systems, a pattern chooser and design mistakes, each as a principle and
  then its Cicada form. The consumer skill routes to its sections.
- Example 20, `examples/src/websocket_session.rs`: a session actor keeps at most 100 unacknowledged frames of at most
  1024 UTF-8 bytes, numbered 1 to 2^53 − 1, and a client's cumulative acknowledgement. `Enqueue` appends a frame and
  replies `Accepted` with the request's message id in one commit, or replies `Rejected` (`InvalidBody`, `BufferFull`,
  `SequenceExhausted`) and changes nothing; a reply actor that is gone rejects the commit. A NUL character is refused
  by Cicada at the send, before the session. Only a valid, larger `Ack` of the stream trims frames.
- `websocket_session::bridge` serves one socket from the session's state with public `ActorSystem` reads, sends and
  the change feed: it subscribes before reading, reads again on a hint of its exact address, on `Resync` and every
  second, writes `Hello` and the frames above the acknowledgement, and forwards the client's `Ack`. Socket writes and
  store operations have a five-second bound; a missing session, a store error or uncertain send, the end of the feed,
  invalid input, the client's close and shutdown end both halves. `websocket_session::adapter` puts it behind the
  axum route `GET /sessions/{stream}/socket` with 4 KiB inbound and 16 KiB write limits; the route authenticates
  nobody. `cargo run -p cicada-examples --example websocket_session` serves it on loopback with a minimal browser
  client that keeps a per-stream cursor, acknowledges replays again and reconnects on a gap. Its producer emits
  through `websocket_session::emit_and_wait`, which waits for the outcome of its own Emit before it reads the answer.
- The examples crate turns on axum's `ws` feature and tests with `tokio-tungstenite` 0.29.
- The demo's browser client is tested as it ships, in Node against fake sockets, storage and timers
  (`examples/tests/websocket_session_client.test.mjs`, Node's built-in test runner, no packages): replays, gaps,
  old sockets, a lost cursor and other streams. The gate's full checks run it as `client-tests`, which needs
  Node 26 or later as `node` on PATH and fails when it is missing or older. No real browser runs.

## 0.19.1 — 2026-11-16

The consumer skills as a Claude Code plugin (ADR 0049), beside the release archive. Existing APIs, wire formats,
contract hashes, store schema and guarantees are those of 0.19.0.

### Added

- This repository is a Claude Code plugin marketplace: `.claude-plugin/marketplace.json` lists one plugin, `cicada`,
  whose source is the repository root, and `.claude-plugin/plugin.json` gives its name and the workspace version. Its
  skills are those of `skills/`, found by Claude Code, so far `/cicada:cicada`. A consumer with Git read access runs
  `claude plugin marketplace add helico-tech/cicada.rs` and `claude plugin install cicada@cicada`, and updates it
  through `/plugin`. The plugin follows `main`: Claude Code fetches it again when the version changes, so it can hold
  documentation changed after the release tag, and it has no `SOURCE.json` (the resolver reports `revision_match`
  `unknown`). The release archive `cicada-skill-vX.Y.Z.tar.gz` is unchanged and stays the tag-exact way.
- `examples/tests/skill.rs` checks the exact fields of both manifests, the plugin's version against the workspace,
  that each folder of `skills/` is a real folder with a regular `SKILL.md`, that the manifests and `skills/` hold no
  symbolic link, and that no other plugin component (`commands/`, `agents/`, `hooks/`, `bin/`, `output-styles/`,
  `workflows/`, `themes/`, `monitors/`, `.mcp.json`, `.lsp.json`) is at the root. `scripts/release-check.sh` refuses
  a release whose `plugin.json` is missing, is not JSON or has no string version equal to the tag's, before anything
  is pushed.

### Changed

- The skill `cicada` says to replace `<this skill's folder>` with the actual installed path, quoted for the shell, and
  explains updates of a plugin through `/plugin` apart from the staged comparison of an archive, with how to switch
  from an archive without losing local edits or keeping two copies.

## 0.19.0 — 2026-11-15

Node details (ADR 0048): each node row says which machine wrote it, with which Cicada version, under which label.
A breaking Rust API release, as public structs gain fields; the HTTP fields are optional. The store schema goes to
version 7 with an additive migration: running 0.18 nodes keep working, but cannot restart once a 0.19 node has
migrated the store. No guarantee, actor contract or contract hash changes.

### Added

- `NodeConfig::label: Option<String>`, default `None`: a free text shown with the node, such as the application and
  its version. A present label is not blank, has no NUL and at most 200 characters (`limits::MAX_ID_LENGTH`), and is
  kept as given, outer spaces included; a bad one is a `StartProblem` at `initialize` and `start`.
- A started node captures its OS host name once (through `whoami` 2), the version of the `cicada` crate and its label,
  and writes them with every heartbeat of its row, replacing all three, absent ones included. A host name the lookup
  cannot give, or one that is blank, holds NUL or is longer than 200 characters, is left out with a debug diagnostic
  that does not show it; the node still starts. `initialize`, `run_due_turns` and a worker over HTTP add no row.
- `NodeInfo` and `NodeView` gain `hostname`, `cicada_version` and `label`; `GET /nodes` and `GET /nodes/{node}` serve
  them as `hostname`, `cicadaVersion` and `label`, left out when absent. A client of this version reads an older
  server's nodes with the fields as `None` (an explicit `null` too); older clients ignore them.
- `cicada-app`: `--node-label` and `CICADA_NODE_LABEL` for `serve` and a worker on the store, with the precedence flag,
  variable, host `NodeConfig`, none. The variable is read as given: empty is unset, blank is a usage error (exit code
  2), as is a bad flag; a bad label of the host fails the start (exit code 1). A worker over HTTP refuses the flag, as
  it has no node row, and reads neither the variable nor the host's label.
- Node tables show `HOSTNAME` after `ID`; `-o wide` adds `VERSION` and `LABEL` after `HOSTED`, and the TUI's nodes
  screen does the same. Missing values show `-`. In table and TUI cells, newline, carriage return and tab show as `\n`,
  `\r` and `\t` and other control characters as `\u{hex}`; JSON and YAML keep the text.

### Changed (breaking)

- `NodeConfig`, `NodeInfo` and `NodeView` have new public fields: a struct literal without `..NodeConfig::default()`
  (or the like), or an exhaustive destructuring, no longer compiles.
- Store schema version 7 adds the nullable columns `hostname`, `cicada_version` and `label` to `nodes` on SQLite and
  PostgreSQL. 0.18 nodes that are already running keep reading and writing their rows (their inserts have no details,
  their updates leave another writer's details in place); a 0.18 binary refuses to open the migrated store, so an old
  node cannot restart or roll back. Replace the old nodes during the rollout.

### Upgrading

- The details are display only. They do not make an id unique or authenticated: nodes that share an id share a row,
  the last writer's details win and a 0.18 writer can leave stale ones. Choose a stable id per node with
  `CICADA_NODE_ID` where an id should survive a restart, and keep it unique among live nodes. The host name can
  identify a machine or container; the API's existing access control covers it.

## 0.18.12 — 2026-11-15

Conformance fixtures for other implementations. Existing APIs, wire formats, contract hashes, store schema and
guarantees are those of 0.18.11.

### Added

- Fixed, language-neutral test data in `fixtures/` (ADR 0047), format 1, with JSON inputs and bodies as strings:
  `canonical.json` (canonical JSON text and its `sha256:` hash, including key order by UTF-8 bytes, escapes, integer
  and float spelling, subnormals, underflow, notation thresholds and refused inputs), `contracts.json` (contract
  hashes with schema descriptions stripped at every traversed keyword and kept in data and names), `leases.json`
  (the four lease operations' bodies: Rust's exact output, normalized inputs, and refusals at decode or conversion)
  and `status.json` (success statuses, the status classification of ADR 0040 and the registration exceptions).
- `crates/cicada/tests/fixtures.rs` checks them against the implementation through public APIs, with no variable that
  rewrites them; the client's status classifier, its scripted operations and the OpenAPI document read
  `status.json` too. A dependency update that changes a covered canonical output or hash now fails these tests.
- Each release from this one on carries `cicada-fixtures-vX.Y.Z.tar.gz` (the four files and `SOURCE.json`) beside
  the skill archive. `scripts/package-fixtures.py vX.Y.Z DIR` packages it from the tag's Git objects. Earlier
  releases gain no fixture archive.

### Changed

- The canonical number format is a written rule (ADR 0047): shortest round-tripping digits, fixed notation for decimal
  exponents -5 to 15 with `.0` on whole floats, a signed exponent otherwise, `-0.0` kept. It is the output of
  serde_json 1.0.151 (`preserve_order`, `float_roundtrip`) with zmij 1.0.23, which the fixtures record; other
  dependency versions or merged features are not certified by them.
- `scripts/gate.py release` packages and verifies both archives before the tag push, saves their name-to-digest map
  and refuses a retry whose archives differ, resumes a draft holding any matching subset by uploading only the
  missing assets, and refuses the single-digest state of an earlier driver (resume that release with its own pinned
  runner). The skill archive's command, contents and bytes are unchanged.

## 0.18.11 — 2026-11-15

A documentation correction. Existing APIs, limits, wire formats, contract hashes, store schema and guarantees are those
of 0.18.10.

### Fixed

- The descriptions of `LeaseTurnsRequest`, in rustdoc and in `docs/openapi.json`, state the limits the core checks:
  1 to 100 types (`MAX_LEASE_TYPES`) and 1 to 100 turns (`MAX_LEASE_BATCH`), not 1 to 64 types and 1 to 256 turns.
  The test `the_lease_request_documents_the_limits_the_core_checks` compares the generated descriptions with these
  constants and `MAX_ID_LENGTH`.

## 0.18.10 — 2026-11-15

A new ready-made actor. Existing APIs, wire formats, contract hashes, store schema and guarantees are those of 0.18.9.

### Added

- The heartbeat watch, `cicada.heartbeat-watch` (`HeartbeatWatchActor`, `HeartbeatWatch`, `HeartbeatWatchMsg`,
  `HeartbeatWatchState`, `HeartbeatStatus`, `InvalidHeartbeat`): it sends a stored alarm to a fixed target once when no
  `Beat` was handled within the allowed silence. A create leaves it `waiting`; each `Beat` sets `lastBeatAt` to its
  store time, replaces the armed `Expire` at `lastBeatAt` plus the silence, and makes it `alive`; the due `Expire`
  sends the alarm (watch as sender, new id, the stored retry policy, no correlation id) and makes it `silent` in one
  commit, arming nothing more. The next `Beat` starts a new round without a recovery message. `Rearm` arms a lost or
  failed timer again at the unchanged deadline. Only the armed timer sent by the watch counts: an early one re-arms at
  the deadline, any other `Expire` changes nothing. Its contract is `docs/reference/contracts/cicada.heartbeat-watch.json`.
- Example 19, `examples/src/heartbeat.rs`: a nightly import watched with 25 hours of allowed silence, a first `Beat`
  with the create, one alert for a missed night and a silent recovery.

## 0.18.9 — 2026-11-15

A tooling release: local check evidence and a local release driver replace the automatic GitHub Actions (ADR 0046).
The library, its API, wire formats, contract hashes, store schema and guarantees are those of 0.18.8.

### Added

- `scripts/gate.py`, the local gate. `run [REV] [--e2e]` checks a commit's exact tree in an owned worktree
  (`.claude/worktrees/gate`) with the full policy of `scripts/gate-policy.json`: the Python tests, fmt, clippy with
  warnings denied, the workspace tests with PostgreSQL, each feature of cicada and cicada-app alone, the app-alone
  tests and the dependency-tree checks of `scripts/ci/`, and with `--e2e` the unfiltered Docker suite. It records the
  result in Git's common directory, shared by every worktree. A commit that changes only allowed Markdown since a
  full pass gets fresh docs checks instead. `status` explains the evidence of a commit; `recover` clears an
  interrupted run once its processes are gone.
- A pre-push hook (`install-hook`) that refuses a push of `main` without passing checks for its tip, a non-fast-forward
  or deleted `main`, a new version tag without checks, E2E and a place on the remote's accepted `main`, and any change
  to an existing remote version tag.
- `release vX.Y.Z [REV]`, the local release: it pins one commit, checks the version and dated notes, obtains the
  evidence, pushes `main` without force, tags, packages the skill, pushes that tag object and publishes a verified
  draft GitHub Release. A retry resumes the same commit and tag object; a published Release is never changed.

### Changed

- `.github/workflows/ci.yml` runs only when started by hand (`python3 scripts/gate.py checks --scope full`, no evidence,
  no Release). `.github/workflows/release.yml` is gone: pushes, pull requests and tags start no workflow.
- `scripts/release-check.sh` checks the checked-out commit, refuses a local tag that points elsewhere, and gains
  `--before-push`, which leaves out the fetch and the `origin/main` ancestry check.
- A remote version tag is never deleted, also when its checks failed before a Release existed (ADR 0046 supersedes
  that part of ADR 0016): a correction is a new version.

## 0.18.8 — 2026-11-15

A test-only release: a flaky PostgreSQL test is fixed. The library, its API, wire formats, contract hashes, store
schema and guarantees are those of 0.18.7.

### Fixed

- `a_cancelled_close_leaves_its_resources_to_the_final_drop_or_the_runtime_teardown_without_a_task`
  (`crates/cicada/src/tests/postgres/changes.rs`) no longer fails at random under load. It counted every task on the
  store's runtime, so sqlx's own connection cleanup could raise the count. It now polls and drops the cancelled close
  on a fresh current-thread runtime that runs nothing else, and asserts that no task is alive there; the store's
  setup, the ended change stream and both teardown legs stay on the store's runtime. The SQLite twin is unchanged.

## 0.18.7 — 2026-11-14

A correction-only release: the record of the dead-letter upgrade of 0.17.0 now says what its check does. The library,
its API, wire formats, contract hashes, store schema and guarantees are those of 0.18.6.

### Fixed

- The doc comment of `check` in the worked example `examples/src/dead_letters_upgrade.rs` no longer suggests that the
  schema and the decoder agree on every field of a letter: neither `check` nor `ActorSystem::create_actor` evaluates the
  JSON Schema, and the cited test covers the payload fields of a letter only. Before anything is deleted, `check`
  refuses NUL in strings or keys, a state deeper than 64 levels, a state that does not decode as the 0.17.0 state, and an
  address repeated in the export.
- The archived design and task 3 of `deep-failure-notices` carry marked correction notes saying the same; their
  original wording is kept.

## 0.18.6 — 2026-11-14

A process-only release: the loops that build Cicada hand user documentation to the docs session (ADR 0045). The
library, its API, wire formats, store schema and guarantees are those of 0.18.5.

### Changed

- Every built change carries `docs-handoff.md` for the docs session instead of editing the README or the handwritten
  docs, and a doctest, link, guarantee row or skill route that needs new prose keeps the change from landing until the
  docs session prepares the fix (the build, design and review loops and `openspec/config.yaml`).

## 0.18.5 — 2026-11-14

A cancelled flow runs its cleanup: `Flow::on_cancel`, with a default that does nothing, runs over a journal of its own
after `FlowMsg::Cancel`, and only its success marks the run cancelled (ADR 0044). This completes the six changes of
the flow line. The flow wire and every contract hash stay those of 0.18.0; no store schema and no guarantee changes.
Every host and worker of a flow type must run this release and the same cleanup code before a run is cancelled: a node
of 0.18.4, or code with the default cleanup, marks the run cancelled without the intended cleanup, although the hash
is the same, and a node of 0.18.4 refuses the messages of a cancelling run for good. Runs cancelled by 0.18.4 stay
cancelled and are never finalized.

### Added

- `Flow::on_cancel(&self, cleanup: &mut Cleanup, input)`, a default-success hook that runs only after a `Cancel`
  reached a running run, never after the flow returned `Ok`. `Cleanup` dereferences to a `Step` over the cleanup
  journal: the same helpers, rules and limits (one new entry per turn, the first latch wins, 1000 entries), ids of
  its own and step keys `<run address>/cancel/<id>`; request routes and the self-send check use the run's own address.
- Lookups of the main journal, which never changes once the run is cancelling: `Cleanup::main_key(id)`, the key a main
  step had or would have had, also when its result was never saved; `main_result::<T>(id)` and `main_request::<T>(id)`,
  `None` only when the id is absent; `main_reply(&request)`, a `#[must_use]` `MainReply::{Open, Replied(T), Closed}`
  decided by closed main waits alone, so it stays the same through the cleanup whatever replies come; and the raw
  `main_journal()`. Lookups consume no id and may repeat; a wrong kind, an invalid id or a decoding failure fails the
  turn for good, also when the error is caught, and a caught decoder panic leaves the in-progress marker.
- A cleanup wait may name its own earlier requests and main requests that no closed main wait names (never-awaited
  ones and those of an interrupted open main wait), mixed in one join; each in one cleanup wait only. A request a
  closed main wait names, a first wait's loser included, needs a new cleanup request.
- Example 18, `flow_resources`: a job that owns a sandbox; cancelled, its cleanup stops the sandbox, waits for the
  confirmed removal, releases the capacity by the reservation's key and reports, with owners that fence late work.

### Changed

- `FlowMsg::Cancel` to a running run now marks it `cancelling` and arms a cleanup `Continue` (due now, with
  `Flow::retry` and the `Cancel`'s correlation id) in its one commit, still without running flow code or cloning the
  input; the cleanup marks it `cancelled` in later turns, at least one even with the default hook. A status read right
  after the `Cancel` turn shows `cancelling`, and the `Cancel` turn now sends one message, the cleanup's `Continue`.
- A cancelling run executes only its cleanup: the phase comes from the saved status, so a stale, retried, redriven or
  public `Continue` normalizes and runs the cleanup, never main code. `Cancel` to a cancelling run is a no-op that
  writes nothing and resets no retry; a public `Continue` recovers a cleanup whose continuation failed, ran out of
  attempts or was purged. A `Reply` to a cancelling run passes the same checks, closed waits of both journals included,
  and closes only the open cleanup wait; the main journal is never rewritten.
- A cleanup that fails keeps the run cancelling with its cleanup progress. A cleanup's last send and the status
  `cancelled` are separate commits. Delete stays immediate and runs no cleanup. Successful finalization sends no
  synthetic `Failed` or `Stopped`.
- The descriptions of `FlowMsg` and `FlowStatus` in every flow contract describe the new behaviour; the schema and
  the contract hashes are unchanged.

## 0.18.4 — 2026-11-14

A host can cancel a running flow: `FlowMsg::Cancel` ends the run in one turn of its own, keeping its progress (ADR
0044). The flow wire and every contract hash stay those of 0.18.0; no store schema and no guarantee changes. A node of
0.18.3 refuses `Cancel` for good and leaves the run running, so upgrade every host and worker of a flow type before
sending it. This release runs no cleanup: a cancelled run's requests, children and external resources keep running.

### Added

- `FlowMsg::Cancel` to a running run cancels its armed `Continue` (a sleep's timer, a deadline, a retry in backoff or
  the next execution), sets the status `cancelled` and clears `armed`, in one commit with the `Cancel`'s completion. It
  runs no flow code, clones no input and keeps the input, the journal, the replies and an open wait exactly as they
  were. It needs no armed message: a run that was never started, is parked at a wait, lost its timer or cannot replay
  is cancelled the same way. It sends nothing, installs no watch, stops nothing and purges nothing.
- Any sender may cancel: an outside caller, another actor, an operator retry of a failed `Cancel` or its redrive by
  the dead letters. There is no sender check beyond the host's own authorization.

### Changed

- A cancelled run ignores `Continue`, `Reply` (before its value is checked) and `Cancel`, writing nothing, as a done run
  does; a `Cancel` to a done run is a no-op. A new job needs a new run key.
- A cancelling run now refuses `Cancel` for good too, as it refuses `Continue` and `Reply`: the cleanup phase needs
  the finalizer of a later release.
- `Cancel` is handled in mailbox order (deliverAt, then seq) and never preempts a turn: a running execution may commit
  its step first, and its effects are not undone. A reply or a timeout decision committed before the `Cancel` stays
  saved, but no flow code consumes it. Sending `Cancel` only queues it; read the run's status (or reread after a change
  hint) to learn that it was cancelled. A paused run takes it after resume; a purge or a delete discards a queued one.
- A successful `Cancel` is an ordinary done turn: the cancelled armed message has no turn and tells no watcher, and no
  synthetic `Failed` or `Stopped` is sent. A rejected commit saves nothing and is not retried by the sender's retry
  policy; a commit whose answer was lost may have applied, so reread the status or resend `Cancel`, which is
  idempotent.
- The descriptions of `FlowMsg::Cancel` and `FlowStatus` in every flow contract describe the new behaviour; the schema
  and the contract hashes are unchanged.

## 0.18.3 — 2026-11-14

A flow can wait for several replies with one durable wait: `Step::wait_all` and `Step::wait_all_timeout` join every
reply, `Step::wait_first` and `Step::wait_first_timeout` take the first (ADR 0044). The flow wire and every contract hash
stay those of 0.18.0; no store schema and no guarantee changes. A node of 0.18.2 refuses for good the reply that would
close a join of several requests or of mode first, so upgrade every host and worker of a flow type before its code
joins. A join of one request is the single wait that 0.18.1 and 0.18.2 already run.

### Added

- `Step::wait_all(id, &requests)` returns `Vec<T>` and `Step::wait_all_timeout(id, &requests, timeout)` returns
  `Vec<Waited<T>>`, one slot per request in the order of `requests`: `Received` with the reply, or `TimedOut` for a
  request whose reply had not come when the join timed out, so a timeout keeps the replies that came.
  `Step::wait_first(id, &requests)` returns `(usize, T)`, the winning request's position in `requests` and its reply,
  and `Step::wait_first_timeout` returns `Waited<(usize, T)>`. Each borrows a slice (a `Vec` or an array) of 1 through
  100 distinct earlier requests that no other wait names, typed by one reply `T`; an enum gives replies of several
  shapes one type. One wait entry holds a join; deadlines, early replies, zero timeouts, the first latch and decode
  failures follow the single timed wait.
- The winner of a first join is the listed request whose reply the run accepted first, in the order its replies are
  kept, also when they came before the join; not the first in `requests`.
- Example 17, `flow_approval`, adds a sign-off that joins the approvals of several teams for a week, and a quote that
  buys from the first supplier to offer.

### Changed

- A reply to a request of the open wait keeps its value and closes the wait only once it has enough replies (all of
  them, or any one for a first join), cancelling the deadline's `Continue` and arming one due now with its correlation
  id; a partial reply leaves the armed continuation and the deadline as they were. Closing a join closes all its
  requests: late replies to losers or missing positions are ignored before their values are checked, their targets
  keep running, and no later wait can name them.
- `Step::wait` and `Step::wait_all` of one request save the same entry and replay each other's, as do `wait_timeout` and
  `wait_all_timeout`. A saved wait whose list, order, mode or deadline presence differs from the call fails for good
  with a diagnostic that names both lists; a saved join no longer names a later release.
- A decode failure of a saved reply names its position and request.
- The description of the wait entry in a flow's contract describes joins; the hashes are those of 0.18.0.

## 0.18.2 — 2026-11-14

A flow's reply wait can give up at a deadline: `Step::wait_timeout` returns `Waited::Received(T)` or
`Waited::TimedOut` as data, decided once in a commit of its own before later code runs (ADR 0044). The flow wire and
every contract hash stay those of 0.18.0; no store schema and no guarantee changes. A node of 0.18.1 refuses for good the
reply to a wait with a deadline, so upgrade every host and worker of a flow type before its code waits with one.

### Added

- `Step::wait_timeout(id, &request, timeout)` returns `Waited<T>` (`#[must_use]`, `Received(T)` or `TimedOut`). The
  deadline is the store time of the claim of the turn that creates the wait plus `timeout`, rounded up to microseconds,
  saved in the wait entry's `until`; replay uses it and ignores `timeout`. A timeout longer than `MAX_DELAY`, or a
  deadline after `MAX_INSTANT`, fails the turn for good, also when the reply is already kept. A new wait without its
  reply commits open with a `Continue` due at the deadline, a timer for observers; a zero timeout commits open first
  too. A new wait whose reply came early commits received and arms a `Continue` due now.
- At or after the deadline, a `Continue` that executes the flow with no reply kept commits the wait timed out
  (`received` empty) and a `Continue` due now with its own correlation id, running no code after the wait; the next
  execution returns `TimedOut`. Before the deadline, an execution (a poke, a retry, a deliver-now) re-arms at the same
  deadline and saves nothing. A kept reply decides received, also past the deadline.
- Example 17, `flow_approval`, waits a week for the decision and tells the requester when the purchase expired.

### Changed

- A reply closes an open wait with a deadline as it closes one without: it never reads the clock, cancels the
  deadline's `Continue` and arms one due now with its own correlation id. Which of a reply and the deadline's
  `Continue` wins is the run's mailbox order; a committed outcome never changes, and a later reply is ignored before its
  value is checked. A timeout stops nothing of the target's work. A cancelled, purged or failed deadline `Continue`
  leaves the wait open, with no polling, until a reply or a public `Continue`.
- `Step::wait` on a saved wait with a deadline, and `Step::wait_timeout` on one without, fail for good with a
  diagnostic that names the other helper. Only a saved join, and a reply that would close one, still name a later
  release.
- The description of the wait entry in a flow's contract describes the new behaviour; the hashes are those of 0.18.0.

## 0.18.1 — 2026-11-14

A flow can ask an actor for work and wait for its reply, durably: `Step::request` sends a message that carries a typed
reply route, and `Step::wait` parks the run with no handler open and no polling until the target replies (ADR 0044).
The flow wire and every contract hash stay those of 0.18.0; no store schema and no guarantee changes. A node of 0.18.0
refuses `Reply` for good and cannot replay a request, so upgrade every host and worker of a flow type before its code
requests.

### Added

- `Step::request(id, to, build)` returns a `Request<T>`. `build` gets a `ReplyTo<T>`, `{run, request}`: the run's
  address and the request's fresh message id, which the target's message carries (a field `reply: ReplyTo<JobResult>`
  types the request). The create, the message, the request entry (`reply: true`) and the next `Continue` commit
  together, as for `Step::send`; replay returns the saved request without converting, building or serializing anything.
  A caught panic in the builder fails the turn for good.
- `Step::wait(id, &request)` returns the reply decoded as `T`, only on replay of a committed outcome. A new wait whose
  reply came early saves itself closed and arms the next `Continue`; one whose reply has not come saves itself open and
  parks the run: `armed` is `null` and no `Continue` is sent. A public `Continue` replays a parked run and parks it
  again without a new entry. A reply that does not decode as `T` fails the turn for good and keeps the outcome: fix the
  code and send a public `Continue`. The wait has no timeout; joins and deadlines come later.
- `ReplyTo::send(turn, &value)` replies from the target's turn: it encodes and checks the value at once (no NUL, at most
  61 levels deep, else `TurnError::Invalid`), and its future borrows only the turn. The reply is due now, carries the
  turn's correlation id and has no retry policy. A reply to a deleted run rejects the target's whole commit.
  `ReplyTo<T>` has one schema and wire form for every `T`; adding it to a target's message changes that target's
  contract like any field.

### Changed

- A running run handles `FlowMsg::Reply` without running flow code. It ignores, writing nothing, a reply that names no
  request of the run, comes from another address than the request's target (an HTTP send has none; a delegate, a child
  and a dead-letter redrive have their own), repeats a kept reply or names a closed wait; only then is the value
  checked, and a NUL or more than 61 levels fails it for good. The first eligible value is kept. When the open wait
  waits for it, the same commit closes the wait, cancels any armed continuation and arms a `Continue` with the flow's
  policy and the reply's correlation id; an early reply leaves `armed` alone. A done or cancelled run ignores `Reply`;
  a cancelling run still refuses it.
- A saved request or single wait replays; a saved join or wait with a deadline, and a reply that would close one, fail
  for good with a diagnostic that names a later release. A failed send or request now names its kind in its error
  (`request \`go\` to … could not be checked`). The diagnostics of `Cancel` and of a cancelling run are reworded.
- The descriptions of `FlowMsg::Reply`, the send entry's `reply` and the wait entry in a flow's contract describe the new
  behaviour. Descriptions are not part of a contract's hash: the hashes are those of 0.18.0.

## 0.18.0 — 2026-11-14

A breaking release for systems with flows: a flow can send actor work atomically with its progress (`Step::send`), and
the flow wire gains the shape that later releases fill with requests, reply waits, timeouts, joins and cancellation
(ADR 0044). Every hosted flow's contract changes, so a node of 0.18.0 that hosts a flow type refuses to start against
its registration of 0.17; no schema of the store, no other contract and no guarantee changes. Keep the flow types
running on pinned 0.17 binaries and host the new code under new type names, or drain and archive the runs and reset
the registrations before upgrading ([Upgrading](docs/operations.md#upgrading)).

### Changed

- **Breaking.** The contract of every flow type changes. `FlowMsg` gains `Reply { request, value }` (`value` is
  required and may be `null`) and `Cancel`; `FlowStatus` gains `Cancelling` and `Cancelled`; `JournalEntry` gains
  `Send { id, to, message, create, reply }` and `Wait { id, requests, mode, until, outcome, received }`; `FlowState`
  gains `replies` (at most 2000 `FlowReply { request, value }`) and `cleanup` (a second journal of at most 1000
  entries, with ids of its own). The new types `CreateKind`, `WaitMode`, `WaitOutcome` and `FlowReply` are re-exported
  by `cicada-actors`. An exhaustive `match` on `FlowMsg`, `FlowStatus` or `JournalEntry`, and a `FlowState { .. }`
  literal without `..FlowState::new(input)`, no longer compiles.
- A state saved by 0.17 decodes: the new fields default to empty, and the depth of a saved step result is not checked
  again. That does not make the registrations compatible; a decoded state is not a migration.
- Decoding a `FlowState` checks the rules of ADR 0044 across fields: send message ids unique across both journals,
  waits that name earlier requests of their journal (cleanup may name a main request that no closed main wait names),
  at most one wait per request in a journal, an open wait only last, a saved selection that matches its outcome and
  mode and names kept replies in request order, replies that name requests once, deadlines at most `MAX_INSTANT`, and a
  status that agrees with `armed`, `cleanup` and any open wait. The schema describes the fields, lengths, patterns and
  names; these checks are not part of it.
- This release refuses `Reply` and `Cancel` for good, and a `Continue` to a cancelling run, with a diagnostic that names
  the later release they need; a `Continue` to a done or cancelled run does nothing; replay stops for good at a saved
  request or wait. Equal contract hashes in the later releases do not mean equal behaviour: upgrade every host and
  worker of a flow type before using a feature of a later release.

### Added

- `Step::send(id, to, message)`: a new send creates its target first if asked (`Target::create`, independent, or
  `Target::child`, a child of the run) and enqueues the message, and the runner commits the create, the message, the
  send entry and the next `Continue` together. The entry saves the destination, the generated message id and the
  create kind, never the message or the state. The message is due now, carries the executing `Continue`'s correlation
  id and has no retry policy: a send promises enqueueing once per committed entry, not the target's success. Replay
  compares only the id and the kind and never converts or serializes the arguments; the code that builds them still
  runs on every replay. A send to the run itself, a target or message that does not convert or encode, a type that is
  not registered or does not accept the message, and an initial state that is `null`, holds a NUL or is too deep (also
  for a target that exists) fail the turn for good; a failed read of the type registry is an ordinary failure of the
  cause `node`; a missing target or a child create of an actor owned elsewhere rejects the commit, and a public
  `Continue` recovers the run. A caught panic while the arguments are converted fails the turn for good.
- `Target<'a, R, S>`: a borrowed ref with an optional borrowed initial state; `&ref` converts into
  `Target::existing(&ref)`.
- Tests: the typed state checks, the latch and conversion order of a send, atomic create and send on virtual time,
  replay without another message, core create rules, rejected commits and their recovery, a registry outage on SQLite,
  observer headers, the refused messages and phases, progress saved by 0.17, the event's runs with the new defaults
  while its contract keeps its hash, and the onboarding example under a new type name next to a registration of 0.17.

## 0.17.4 — 2026-11-14

A fix of closing a SQL store; no public API, contract, wire format or schema changes.

### Fixed

- `Store::close` on PostgreSQL and SQLite finishes its cleanup even when an earlier call was cancelled, for instance by
  a host's shutdown timeout. Before, the first call set the store closed before it awaited anything, and every later
  call returned at once: a cancelled first call left the main pool's connections (PostgreSQL) or the writer and idle
  readers (SQLite) open until the store was dropped. Now the first poll of every call closes the store to new work,
  ends its change streams and stops new connections; then the calls take turns: a later call resumes the unfinished
  cleanup, and concurrent calls all return once it is done. A close future that is never polled has no effect.
  Cleanup has no time bound: PostgreSQL waits for connections that operations still borrow, SQLite for its writer but
  not for reads in flight. Nothing runs in the background after a cancelled call; the next call or the final drop of
  the store finishes it.
- A SQLite read that ends while its store is closing can no longer put its connection back into the drained pool.

## 0.17.3 — 2026-11-14

A fix of the command line's usage errors; no public API, contract, wire format or schema changes.

### Fixed

- A usage error of an `App` binary no longer prints the password of an address whose password holds a raw `'` (legal in
  a URL, and the character clap quotes with): `postgres://u:S3'CRET@h/db` is printed as `postgres://u:***@h/db`, also in
  the errors of the settings, such as `CICADA_LISTEN`. Adjacent addresses in one value are each hidden:
  `--types 'a://h,,b://u:secret@k'` printed the second password. Hiding stays limited to
  `scheme://user:password@host` in usage errors; a password with a raw `/`, `?`, `#`, `"`, `` ` `` or a space is not
  covered.

## 0.17.2 — 2026-11-14

A skill for coding agents in projects that use Cicada (ADR 0041); no public API, contract, wire format or schema
changes.

### Added

- `skills/cicada`: a skill for coding agents that work in projects using Cicada. Its `SKILL.md` routes each task to the
  guides, examples and code of the Cicada source the project resolves, instead of repeating them, so a project on an
  older release reads that release's docs. Its helper `scripts/cicada_source.py` (Python 3.11 or newer) finds that
  source with locked, offline `cargo metadata` for one target and feature selection, and reports each source group
  with its version, full Cargo source, commit, local changes and docs as JSON. A checkout that git cannot read is
  reported as unknown, never as a match. It never fetches, installs, writes a lockfile or changes the project.
- Each GitHub Release from this one on attaches `cicada-skill-vX.Y.Z.tar.gz`: the skill, its helper and `SOURCE.json`
  (repository, tag, commit, version), packaged from the tag's commit by `scripts/package-skill.py`. A skill that cannot
  be packaged, or whose version differs from the tag, stops the release; `scripts/release-check.sh` checks the version
  too.

## 0.17.1 — 2026-11-14

A fix for PostgreSQL stores; no public API, contract, wire format or schema changes.

### Fixed

- Closing a PostgreSQL store no longer leaves the listener's probe running. The probe ran in a task of its own, which
  the stop of the listener did not end, so it kept the listener's pool of two connections open after the store was
  closed. It now runs inside the listener's task and ends with it, and both connections close.

## 0.17.0 — 2026-11-14

A breaking release for systems with dead letters: a letter keeps every payload that was accepted when it was sent, so
a failure at the depth limit can be watched, kept and redriven (ADR 0043). The contract of `cicada.dead-letters` and
the type `DeadLetter` change; a `Failed`, every other contract and the store stay as they were, and no schema of the
store changes. A system without dead letters can deploy it rolling: nodes of 0.16 and 0.17.0 share a database. A system
with dead letters moves its letters in a maintenance window ([Upgrading](docs/operations.md#upgrading)).

### Changed

- **Breaking.** A dead letter holds its payload in `payload`, as before, when it is at most 61 levels deep, and
  otherwise as compact JSON text in the new field `payloadJson`; a letter holds exactly one of the two, which the
  decoder and the schema of the state both check (`422` over HTTP for both, neither or `payloadJson: null`). No value
  inside a payload is read as a marker. Before, the turn that would record a payload of 62 to 64 levels failed and no
  letter was kept. The contract hash of `cicada.dead-letters` changes, so a node of 0.17.0 that hosts it refuses to
  start against the registration of 0.16.
- **Breaking.** `DeadLetter::payload` is a `LetterPayload` (`Value` or `Json`, re-exported by `cicada-actors`), whose
  `value()` returns the payload and parses the text only when it is called; reading a state never parses it, and a
  letter is written back in the form it was read in.
- A `Redrive` of a letter whose text cannot be parsed records `redriveError` `The kept payload cannot be read: …`, and
  one whose payload the send refuses (deeper than 64 levels, a NUL character) records the error of the send; nothing
  is sent and the letter keeps its text, and a `Discard` or another letter's `Redrive` works as before.
- serde_json parses JSON text with exact rounding (`float_roundtrip`, on the shared dependency of the workspace, so a
  crate that depends on Cicada gets it): a finite float read back from SQLite, a view or the text of a letter has the
  bits it was written with. PostgreSQL still stores a negative zero as a zero.
- The doc comment of `JournalEntry::Sleep` describes the sleep of `Step::sleep`, which shipped in 0.16.6; the contract
  texts of flows change in that description only, and their hashes stay.

### Added

- Example 16, [examples/src/dead_letters_upgrade.rs](examples/src/dead_letters_upgrade.rs): the tested steps of the
  upgrade of the dead letters (`export`, `convert`, `reset`, `restore`), which keep every letter, pause flag and watch
  of independent, childless dead-letters actors that no actor watches, and refuse any other shape, a busy actor and an
  export that is incomplete or stale before anything is deleted. The operations guide's Upgrading says what they
  cannot do: quiescing, the backup, stopping every node of 0.16, and the new identity of the restored actors.
- Tests at the depth limit: a `Failed` of a 64-level payload is written and claimed whole on every backend and read by
  a typed watcher on a node and in a worker over HTTP; numbers in states, payloads and notices are read back with their
  bits on every backend; a refused batch publication is kept by the dead letters and its redrive fails again for the
  state of its run; the event's lifecycle test runs an `Unsubscribe` while its runs exist.

## 0.16.17 — 2026-11-14

Nothing breaks: an `App`'s `worker` runs its actors through a server's HTTP API, without the database, the fifth part
of remote execution. No schema, contract, route, wire format or store behaviour changes; a worker on the store runs as
before.

### Added

- `worker --server URL`, `--context NAME` and `--token TOKEN`, before or after `worker` (ADR 0042, which amends ADR
  0027 for `worker`): HTTP mode, with `cicada::runtime::Worker` over `ActorClient`. `--store` and `--server` or
  `--context` together are a usage error; without them a non-blank `CICADA_STORE` selects the store, else a non-blank
  `CICADA_SERVER` or `CICADA_CONTEXT` HTTP; a token or the config file's current context alone selects nothing. The
  server, token and headers resolve as for the operator commands (a context's token and headers also under a
  `--server`); a worker on the store reads neither the config file nor `CICADA_TOKEN`.
- Over HTTP, `--node-id`, `--concurrency`, `--poll-interval`, `--max-turn` and `--shutdown-grace-period` (flag,
  variable, host's `NodeConfig`, default) and the host's `shutdown_cancel_timeout` set the `WorkerConfig`;
  `--store-schema`, `--store-pool-size`, `--retention`, `--lease-ttl`, `--heartbeat-interval` and `--max-lost-claims`
  are refused (exit 2), and their variables, the host's values of them and `CICADA_LISTEN` are not read. No store is
  opened and no store feature is needed. An `App` with `on_start` refuses HTTP mode (exit 2) before any request.
- The worker's client follows no redirect, retries nothing of its own and gives each request 30 s, with
  `ActorClient`'s 10 s turn timeout for the lease calls. Before the start it lists the types while the server answers
  "unavailable", a second apart and no try after a minute; a refusal fails at once (exit 1). A failed registration
  fails the command (exit 1). A stop calls `Worker::stop` (exit 0); a worker that stops by itself exits 1 with its
  error, also when a stop came at the same time.
- The app guide's [A worker over HTTP](docs/guide/app.md#a-worker-over-http), with a compiled example, and the new
  flags and help of `worker` in `docs/reference/cli.md`.

### Changed

- `worker` without a mode says how to give a store or a server, and `worker -o` says that a worker prints no results;
  `worker --token` on the store is refused as needing HTTP mode.

## 0.16.16 — 2026-11-14

Nothing breaks: a worker runs unchanged Rust actors through any server of the HTTP API, the fourth part of remote
execution. No schema, contract, store behaviour, command line or existing route changes; four routes are added.

### Added

- `POST /leases`, `/leases/renew`, `/leases/release` and `/leases/complete` on the full router (`actor_api`; not
  `actor_api_read`), operationIds `leaseTurns`, `renewTurn`, `releaseTurn` and `completeTurn` (ADR 0040). They serve
  the core's lease, renewal, release and completion on any system of the store, started or not, hosting the types or
  not, with no session: a worker can lease on one server and renew and complete on another. Core alternatives are
  `200` results tagged by `result` (`leased`, `contractMismatch`, `renewed`, `leaseLost`, `completed`, `rejected`); a
  release is `204`. Their bodies refuse unknown fields at every level and a key repeated at any depth (also spelled
  with other escapes), an empty or non-object body and anything after it, with `400` before any operation; the body
  limit and serde_json's nesting limit apply. A completion calls the core once, with no retry, fallback or release.
  They are trusted writes: the host's authentication must cover `/leases` and its children.
- `cicada::api::leases`, re-exported in `cicada::api`: `LeaseTurnsRequest`, `LeaseTurnsResponse`, `TurnLeaseView`,
  `TurnMessageView`, `RenewTurnRequest`, `RenewTurnResponse`, `ReleaseTurnRequest`, `CompleteTurnRequest`,
  `CompleteTurnResponse`, `TurnReportView`, `StateReportView`, `TurnEffectsView`, `TurnSendView`, `ActorCreateView`,
  `WatchChangeView`, `ControlView`, `ControlEffectView`, `TurnFailureView` and `TurnOutcomeView`, with conversions to
  and from the core types. A `TurnMessageView` has every field of `MessageView`, each required (nullable ones as
  `null`), its policies decoded strictly; `epoch`, `version` and `seq` are exact `i64` integers, durations keep
  nanoseconds. `MessageView` is unchanged.
- `ActorClient` implements `TurnSource`, so `Worker::builder(ActorClient::with_client(url, http))` runs actors without
  database access. One request per call (`send_attempts` applies to sends only), each lease, renewal, release and
  completion bounded by `ActorClient::turn_timeout` (default 10 s, positive) through the response body. Errors follow
  the HTTP status alone: `400`, `413` and `422` are `Invalid`; `408`, `429`, `502`, `503`, `504`, transport errors and
  timeouts `Unavailable`; any other status, a malformed body or an unknown variant `Fatal`. A registration conflict
  reads the existing type once and computes the requested hash from the schemas. The `reqwest::Client` keeps its own
  redirect and retry policy: give a worker one without redirects.
- Example 15, `examples/src/remote_worker.rs`: the cleanup singleton in a worker that reaches only the HTTP API, with a
  bearer token and redirects off.

### Changed

- The test `work_that_outlives_the_cancel_timeout_is_no_longer_renewed_and_its_lease_expires` stops the worker only
  once its handler signals that it entered its blocking section.

## 0.16.15 — 2026-11-13

Nothing breaks: a worker runs unchanged Rust actors through a turn source instead of a store, the third part of remote
execution. No schema, contract, route, command line or store behaviour changes; a node runs its turns as before.

### Added

- `Worker`, `WorkerBuilder` (`host`, `observe`, `config`, `build`), `WorkerConfig` (`worker_id`, `poll_interval`,
  `default_max_turn`, `concurrency`, `shutdown_grace_period`, `shutdown_cancel_timeout`) and `WorkerError` (`Start`,
  `Source`, `ContractMismatch`) (ADR 0039). A worker registers its contracts through its source (a conflict is the
  node's `StartProblem::ContractConflict`), leases turns by polling or `run_due_turns`, and runs them with the node's
  executor: the same handlers, buffering, raw sends and creates, timeouts, decode and panic handling, watches,
  controls and observers. Each lease follows the TTL its server granted, with a heartbeat of a third of it; a late
  answer cannot revive an expired lease. Completion keeps one report and one budget of a TTL: unavailable answers are
  retried with that report, `Rejected` replaces it for good with its failure, and only `Completed` ends observers.
  Polling and manual batches share `concurrency`, lease requests in flight included. A lease request answered with a
  contract mismatch, `Invalid` or `Fatal` stops the worker, and `Worker::stopped` returns that error. A worker has no
  node row, sweep or claim limit, and never stops or closes its source.
- `TurnSource`, the async trait a worker leases from (`register_contract`, `list_types`, `lease_turns`, `renew_turn`,
  `release_turn`, `complete_turn`), implemented by `ActorSystem` and `Arc<T>`, and `SourceError` (`Unavailable`,
  `Invalid`, `Fatal`), with the classification of `OpError` the reference source uses.
- The core guide's Run actors in a worker, with a tested example; workers in the architecture and in operations.

## 0.16.14 — 2026-11-13

Nothing breaks: an executor outside the system can complete the turns it leased with the report of its handler, the
second part of remote execution. No schema, contract, route, command line or store behaviour changes.

### Added

- `ActorSystem::complete_turn(&ActorAddress, i64, &MessageId, TurnReport)`, with `TurnReport` (`Returned` with a
  `StateReport` and `TurnEffects`, `Failed(TurnFailure)`, `Cancelled`), `TurnSend`, `CompleteTurnResult` (`Completed`
  with a `TurnCompletion`, `Rejected(TurnFailure)`, `LeaseLost`) (ADR 0038). Any system of the store, started or not,
  commits the report in one fenced commit attempt. It derives the outcome, a failure's retry from the message's own
  policy and failure count, each send's sender and cause, and the event id; a report cannot pick them. A retryable
  failure is allowed only for the causes `handler`, `node` and `timeout`, and `claim-limit` never. A send or create
  beyond the storage limits, or a new state that cannot be stored, fails the message at once without effects. A commit
  the store rejects or refuses commits nothing and returns `Rejected` with the failure to submit next; the executor
  then reports only that failure. A repeated report after its commit applied is `LeaseLost`; no receipt is kept.
  The core has no worker yet.
- `store::ActorCreate`, `store::Control`, `store::ControlEffect` and `watch::WatchChange` are public, as the records of
  `TurnEffects`.
- The core guide's Complete a leased turn, with a tested example, and the completion of leased turns in the
  architecture.

### Changed

- The docs of the claim limit for leased turns now say what the code does: the watchers' notifications are stored
  atomically with the commit that fails the message, also when its acknowledgement is lost; only the observers wait
  until it is confirmed.

## 0.16.13 — 2026-11-13

Nothing breaks: an executor outside the system can lease, renew and release turns through the core, the first part of
remote execution. No schema, contract, route or command line changes. One store behaviour changes: a renewal never
shortens a held lease.

### Added

- `ActorSystem::lease_turns(&NodeId, &BTreeMap<TypeName, String>, usize)`, `renew_turn(&ActorAddress, i64)` and
  `release_turn(&ActorAddress, i64)`, with `TurnLease`, `LeaseTurnsResult`, `RenewTurnResult` and the bounds
  `runtime::MAX_LEASE_BATCH` and `MAX_LEASE_TYPES` (100 each) (ADR 0037). A system without handlers, started or not,
  leases due turns of the selected types for a worker id, once one registry read found every requested contract hash
  (`ContractMismatch` names the first type that is absent or differs, and nothing is claimed). The serving system's
  `lease_ttl` and claim limit apply: a message at the limit fails by one fenced commit and is never handed out. A
  lease carries the claim and the TTL; the caller's deadline is its request time plus the TTL, less
  `min(ttl / 10, 1 s)`. Claims not handed out (a dropped call, a late answer, a stopping system) are released, best
  effort. Renew and release work by actor and epoch on any system of the store, in every life-cycle state; a renewal
  reports a cancel request. No completion yet: a leased turn ends by release, expiry or the removal of its actor.
- The core guide's Lease turns for an executor outside the node, and Leases outside the node in the architecture.

### Changed

- A renewal never shortens a held lease, on every store: it keeps the later of the lease's expiry and store now plus
  the TTL, atomically, and returns that expiry (S5). Nodes that share a TTL see no difference; a peer with a shorter TTL
  can no longer end a lease early.

## 0.16.12 — 2026-11-13

Nothing breaks: a server can register the contract of a type that runs elsewhere, so that it accepts the type's creates
and sends before a worker runs it. The route and the operation are new; no schema, actor contract, command line or
existing route changes. Upgrade a server before a worker registers through it.

### Added

- `ActorSystem::register_contract(&Contract)` and `RegisterContractResult` (ADR 0036): registers a contract without
  hosting the type, on any system, started or not, with no hosted type, node row or change hint. The hash is computed
  from the name and the schemas, also for a contract that carries another one (`Contract::of`). The store's atomic
  registration decides: an equal hash is `Registered` with the stored contract and its first descriptions, another is
  `Conflict` with the registration that stays and the requested hash, and nothing is replaced, even without actors.
  Before the store, each schema must be an object or a boolean, free of NUL characters and at most
  `limits::MAX_SCHEMA_DEPTH` (120) arrays and objects deep, and each message name must obey the send limits; otherwise
  `InvalidContract`. Schemas are not compiled. A node that hosts the type later starts only with an equal hash.
- `PUT /types/{name}` on `actor_api` (operationId `registerType`) with the strict body `cicada::api::RegisterTypeRequest`
  `{state, messages}`: `200` with the stored `TypeView` for a new and an equal registration, `400` for a malformed body,
  any other field (`name`, `type`, `hash`, …) or a path that is no type name, `409 contract-conflict` naming the type
  and both hashes, `422 invalid-contract`. `actor_api_read` answers `405`. The problem types `CONTRACT_CONFLICT` and
  `INVALID_CONTRACT` are new.
- `ActorClient::register_type(&Contract)`: sends only the schemas and returns the stored `TypeView`; a refusal is
  `ClientError::Api` with the problem.
- The core guide's Register a contract without hosting and the HTTP guide's Register a type over HTTP.

### Fixed

- A node's cache of parsed contracts is reused only when the stored JSON matches too, not only the hash: after another
  system removed a type and registered it again with other descriptions, `GET /types` and the resolver of every node
  show the new descriptions.

## 0.16.11 — 2026-11-13

Nothing breaks: a browser page can follow the change hints over HTTP. The route is new; no schema, actor contract,
command line or existing route changes. Upgrade a server before a page uses the route.

### Added

- `GET /changes?prefix=` on both `actor_api` and `actor_api_read` (operationId `streamActorChanges`, ADR 0035): the
  hints of `ActorSystem::changes` as Server-Sent Events, `event: changed` with `data: {"address":"<canonical>"}` and
  `event: resync` with `data: {}`, the first a `resync` once the store's source is live. The prefix is the literal
  one of the listings and other query keys are ignored. No `id` or `retry` field and no replay: `Last-Event-ID` is
  ignored and each request starts with a `resync`. The `200` comes at once with `Cache-Control: no-cache` and
  `X-Accel-Buffering: no`, and a `: keep-alive` comment follows each 15 seconds without output; comments do not mean
  the stream is live. Each response holds one subscription and no queue of its own, so a slow reader gets the core's
  `resync`. The OpenAPI document describes the body as a `text/event-stream` string with examples.
- The HTTP guide's Follow changes over HTTP: the frames, lifetimes, authentication, CORS and proxies, and a browser
  consumer with one worker, at most 1000 pending addresses, resyncs that drop an older incomplete listing, and
  retries that keep a failed address. `cicada-client` gets no method for the stream.

### Changed

- A closed store ends an open change stream without a final event, and `GET /changes` after the close answers an empty
  `200`: the streaming exception to the `503` of a closed store. Stopping a node leaves the streams open, so with a
  page open `serve` may use its whole 5-second drain before it cuts the stream and closes the store.
- The axum service of the HTTP guide closes its store inside the shutdown future, after the node stopped, so open
  change streams end and axum's graceful shutdown can finish.

## 0.16.10 — 2026-11-13

Nothing breaks: a host can follow hints that actors changed instead of polling them. No schema, HTTP route, actor
contract or command line change. On PostgreSQL a commit that changes an actor sends one more notification; nodes of
0.16.9 ignore it, but send no hints: upgrade every node that writes, then let followers subscribe again.

### Added

- `ActorSystem::changes(prefix)`, an `ActorChanges` stream (`Send`, `Unpin`, a cancel-safe `next`) of
  `ActorChange::Changed { address }` and `ActorChange::Resync` (ADR 0034). The first item is `Resync` once the store's
  source is live; read the prefix with `list_actors_with_state` after a `Resync` and each changed address with
  `get_actor`. A committed create, new state (also an equal one), pause, resume, restart and removal with every
  descendant is reported once per transaction, after its commit; more than 100 addresses or 7,998 encoded bytes are one
  `Resync`. Hints carry no state or version, have no history, replay or order across transactions, and a reader more
  than 1024 items behind gets a `Resync`. The prefix is literal, as for `list_actors`. It needs neither `start` nor
  hosted types; `stop` leaves it, `Store::close` ends it.
- Memory and SQLite report the writes through the same `Store` and its clones; a separately opened SQLite file is not
  covered. A SQLite `COMMIT` that fails or whose caller is cancelled settles under its writer before a `Resync`.
- PostgreSQL reports the writes of every node of 0.16.10 or later on the schema: one `@` payload per transaction on
  the store's channel, sent with the wake-ups in one `pg_notify` before `COMMIT`. The listener turns the feed live only
  after its `LISTEN`, also after a reconnect, and a lost connection gives a `Resync`.

### Changed

- `Store::close` ends change streams normally (they end without their backlog, and a new one ends at once), the one
  exception to "every operation fails as unavailable".
- PostgreSQL: a commit that only writes a state now sends a notification too, and a `COMMIT` that fails with SQLSTATE
  `54000` (a full notification queue) is `StoreError::Unavailable`, not `Invalid`; other errors map as before. The
  wake-ups of the dispatch loop also wake once when the listener first has its `LISTEN`.

## 0.16.9 — 2026-11-13

Nothing breaks: a host can list actors with their state in one read per page. The route and the methods are new;
`list_actors`, `GET /actors` and its OpenAPI operation stay as they were. No schema, actor contract or command line
change. Upgrade a server before its clients call the new route.

### Added

- `ActorSystem::list_actors_with_state(prefix, cursor, limit)`, a page of the `ActorSnapshot` that `get_actor` returns
  (address, state, version, `created_at`, `paused`, `parent`), with the prefix, order, cursors and positive-limit rule
  of `list_actors` (ADR 0033). Each page is one read of the store: one `SELECT` per read attempt on SQLite and
  PostgreSQL, one lock in memory. Its rows share one committed snapshot and each state comes with its own version;
  there is no snapshot across pages. The stored JSON is returned without an actor or a schema, also for a state stored
  before the depth limit; one row that does not decode fails the page.
- `GET /actors/states?prefix=&cursor=&limit=` on both `actor_api` and `actor_api_read` (operationId `listActorStates`,
  response `ActorViewPage`): the view of `GET /actors/{type}/{key}` for each actor, in the pages of `GET /actors`,
  limit 1 to 1000, 100 by default. An actor of a type named `states` stays at `GET /actors/states/{key}`. A page holds
  a state three levels deeper, 67 for a state at the limit.
- `ActorClient::list_actors_with_state(prefix, cursor, limit)` for that route. Against an older server it returns that
  server's error and does not fall back to reading each actor.

## 0.16.8 — 2026-11-13

Nothing breaks in the API: an observer can pick timers or the other sends for a header, and `cicada-otel` starts a new
trace for each timer, linked to the turn that set it. No schema, HTTP field or actor contract changes. Traces change on
purpose: an actor that re-arms itself no longer builds one trace that never ends.

### Added

- `cicada::observer::Sends` (`All`, `Timers`, `Others`) and `TurnStart::add_header_for(sends, name, value)`, which
  adds an observer's header to the timers of a turn, its other sends, or all of them; `add_send_header` is `All`, as
  before. A timer is a send to the turn's own actor with `At` or `After`, whatever the time: a zero delay and a past
  instant count, on every send method and for every actor type. Precedence, the limits of a message and the isolation
  of a panicking observer hold for each kind on its own (ADR 0032).

### Changed

- `ActorTelemetry` puts its propagator's headers on the other sends as before and, prefixed with `cicada-link-`
  (`cicada-link-traceparent`), on timers. A turn takes its parent from the plain headers and at most one link from the
  prefixed ones, so a timer's turn is a root span with a link to the turn that set it, and the messages it sends are in
  its trace. A timer that sets its own `traceparent` keeps it as its parent and gets the link too; the all-zero
  workaround now keeps a link. A flow's sleep, a scheduler's `Tick` and the deadline `Flush` of a debouncer or a batcher
  are timers; a flow's immediate continuations and a rate limiter's delayed forward stay in their sender's trace.
- Each attempt of a timer (a policy retry, a re-run after a lost claim, an operator retry) is a root linked to the same
  sender, and the configured sampler decides about these roots on its own: with a parent-based sampler, timers no
  longer follow the sender's sampling decision. Links are best effort: a missing or malformed field, another propagator
  or a full message leaves the link out, and nothing fails. A timer queued before the upgrade keeps its parent until it
  re-arms; an older node ignores the prefixed headers and starts a root without a link.

## 0.16.7 — 2026-11-13

Nothing breaks: a new ready-made actor starts flows from an event. No existing actor, flow contract or schema of the
store changes; a node that hosts the event registers one more type, `cicada.event`.

### Added

- The event (`EventActor`, `cicada.event`, one instance for each business event, built with `Event::named`): its state
  holds up to 100 subscribed flow types, each once and in order, which a host adds with `Subscribe` and removes with
  `Unsubscribe` (an invalid name and a 101st type are refused for good; the registry is read only on publication).
  `Publish { input }` creates one run of each subscribed flow with `FlowState::new(input)` and sends it a `Continue`,
  all in one commit, keyed by the publication's own message id (`orders.receipt/<id>`); `PublishBatch { items }` does
  the same with the input `{"items": [...]}`, so a batcher whose message type is `PublishBatch` feeds it directly.
  `EventMsg::publish` and `EventMsg::publish_batch` build them. A type that is not registered or does not take
  `Continue`, input that a hosting node cannot decode, and the ids `.` and `..` fail the publication for good and start
  no run; a read of the store that fails follows the publication's retry policy. The first `Continue` has the crate's
  shared policy and the publication's correlation id; the run then arms its flow's own policy. The actors guide,
  "Event", has the rules on keys, retries and redrives, repeated ids, validation and depth; the worked example
  `flow_events` starts a receipt and a fulfilment from a placed order and a digest from a batcher. The contract is in
  `docs/reference/contracts/cicada.event.json`, and the sample service hosts the type, with no event at startup.

### Changed

- The actors guide, "Durable sleep": only a zero sleep makes the next turn due at once; a positive duration under a
  microsecond rounds up to one microsecond.

## 0.16.6 — 2026-11-13

Nothing breaks: flows can sleep durably. No state field, message, journal entry or contract changes, so a flow that
starts to sleep keeps its contract hash; no schema of the store changes. Deploy 0.16.6, with the flow code that
sleeps, to every node that hosts a flow before starting runs that use it.

### Added

- `Step::sleep(id, duration)`: a durable sleep inside a flow. A new sleep saves `{"kind": "sleep", "id", "until"}`
  with `until` the claim's store time plus the duration, rounded up to microseconds, and ends the turn; the entry
  commits with the next `Continue`, due at `until`, so no handler stays open while the run waits. A zero duration
  commits too. A replayed sleep returns once store time reaches the saved `until`, whatever duration the code passes
  now; before that it arms a `Continue` due at the same time and saves nothing, so an early `Continue`, a deliver-now,
  a retry or a redrive cannot shorten it. A late wake (pause, outage, a cancelled timer resumed by `Continue`) does not
  sleep again. A new sleep longer than `MAX_DELAY` or ending after `MAX_INSTANT`, a repeated id, a mismatch with the
  saved entry and a 1,001st entry fail the turn for good. The actors guide, "Durable sleep", has the rules; the
  onboarding flow example sleeps a minute before it provisions the workspace, with its type name, input and contract
  unchanged.

## 0.16.5 — 2026-11-13

Nothing breaks: durable flows, a new kind of ready-made actor whose type name the host chooses. A node that hosts a
flow registers its contract at its first start; nothing changes for the other nodes, and no schema of the store
changes.

### Added

- Durable flows (ADR 0031): a multi-step job written as async code. A host implements `Flow` (its type name `TYPE`,
  its `Input`, `run` and, optionally, `retry`) and hosts it with `FlowActor::new`; each run is one actor, named by
  `FlowRun::<F>::named(key)` and created with `FlowState::new(input)`. In `run`, `step.run(id, closure)` returns the
  saved result of a step, or calls the closure with the key `<run address>/<step id>` and suspends: its result
  commits with the next `Continue`, one new step per turn. A public `FlowMsg::Continue` starts a run or recovers one
  whose continuation was cancelled, purged or ran out of attempts; it arms a fresh `Continue` with the flow's retry
  policy (by default the crate's shared one) and the correlation id, and only that armed `Continue` runs flow code.
  The state is `{"input", "journal", "status", "armed"}`, with journal entries `{"kind": "step", "id", "result"}` and
  `{"kind": "sleep", "id", "until"}`; the sleep entry is for a durable sleep of a later release. `FlowState::result`
  reads a saved result. A changed replay, a step id used twice, an early return, a step future dropped while its
  closure runs, a result that cannot be saved and a 1,001st entry fail the turn for good; a closure's error keeps its
  own retryability, even when the flow catches it. Done runs ignore `Continue` and stay until they are deleted. The
  actors guide, "Flows", has the rules; `examples/src/flow_onboarding.rs` is a worked example beside the unchanged
  `steps` example, and the sample service hosts it as `flows.onboarding` without starting a run.

## 0.16.4 — 2026-11-13

Nothing breaks: a new ready-made actor, the batcher. A node that hosts it registers its contract at its first start;
nothing changes for the other nodes, and no schema of the store changes.

### Added

- The batcher (`BatcherActor`, `cicada.batcher`, one instance for each stream or group, built with `Batcher::named`):
  `Add { item }` appends one JSON value, `null` included, in handling order (`BatcherMsg::add` builds one from any
  `Serialize` value). The `Add` that fills the batch, or that is handled at or after its deadline, sends the batch
  with its own item in the same turn, so a stored batch always holds fewer than `maxItems` items; otherwise the first
  item of a batch arms a public `Flush` at its store time plus `maxWait`. A flush sends the fixed message type with
  `{"items": [...]}` to the fixed target, with the batcher as its sender, the settings' retry policy and no
  correlation id, and cancels the armed flush and clears the batch in the same commit; with nothing held it does
  nothing. Its state holds the target, the message type, `maxItems` (1 through 1,000), `maxWait` and the target's
  retry policy, fixed at the create (`BatcherState::new`, checked like a decoded state, fails with `InvalidBatch`),
  and the items, the batch's first time and the armed flush. A flush that fails clears nothing, and an `Add` whose
  flush fails keeps no item: an operator's `Flush`, retry or redrive sends what is held then. `maxItems` bounds the
  count of items, not their bytes, and due times are not run times. Its contract is in
  `docs/reference/contracts/cicada.batcher.json`; the actors guide, "Batcher", has its rules, and
  `examples/src/batching.rs` is a worked example. The sample service hosts the type and creates no batcher.

## 0.16.3 — 2026-11-13

Nothing breaks: a new ready-made actor, the debouncer. A node that hosts it registers its contract at its first start;
nothing changes for the other nodes, and no schema of the store changes.

### Added

- The debouncer (`DebouncerActor`, `cicada.debouncer`, one instance for each key, built with `Debouncer::named`):
  `Submit { to, message, retry }` replaces the kept submission whole, with its correlation id, and arms a public
  `Flush` at the quiet period from the turn's store time, capped by the longest wait from the burst's first
  submission (`DebouncerMsg::submit` builds one from a typed ref and a message of its family). `Flush` sends the kept
  message to its target, with the debouncer as its sender and the kept retry policy and correlation id, and clears
  the burst in the same commit; with nothing kept it does nothing. Its state holds the quiet period and the longest
  wait, fixed at the create (`DebouncerState::new`, checked like a decoded state, fails with `InvalidDebounce`), and
  the kept `DebouncedMessage`, the burst's start and the armed flush. A flush that fails clears nothing: an
  operator's `Flush`, retry or redrive sends what is kept then. Due times are not run times: the longest wait bounds
  the scheduled flush, not one delayed by a pause or an outage. Its contract is in
  `docs/reference/contracts/cicada.debouncer.json`; the actors guide, "Debouncer", has its rules, and
  `examples/src/debounce.rs` is a worked example. The sample service hosts the type and creates no debouncer.

### Fixed

- The README and the core guide count the twelve worked examples, and the core guide's table of examples lists
  `rate_limit`.

## 0.16.2 — 2026-11-13

Nothing breaks: a new ready-made actor, the rate limiter. A node that hosts it registers its contract at its first
start; nothing changes for the other nodes, and no schema of the store changes.

### Added

- The rate limiter (`RateLimiterActor`, `cicada.rate-limiter`, one instance for each limit, built with
  `RateLimiter::named`): its one message, `Submit { to, message, retry }`, reserves the next free slot of a shared
  rate and sends the stored message to the target, due at that slot, with `retry` as its retry policy there
  (`RateLimiterMsg::submit` builds one from a typed ref and a message of its family). Its state holds the rate, the
  burst and the longest delay, fixed at the create (`RateLimiterState::new`, checked like a decoded state, fails with
  `InvalidRate`), and one GCRA timestamp; it keeps no queue. A slot beyond the longest delay, or a message the target
  does not take, is refused for good and reserves nothing; a target that is gone fails the commit. Slots are due
  times, not runs: messages that wait past their slots can run close together. Its contract is in
  `docs/reference/contracts/cicada.rate-limiter.json`; the actors guide, "Rate limiter", has its rules, and
  `examples/src/rate_limit.rs` is a worked example. The sample service hosts the type and creates no limiter.

## 0.16.1 — 2026-11-13

Nothing breaks: a new ready-made actor, the scheduler. A node that hosts it registers its contract at its first start;
nothing changes for the other nodes, and no schema of the store changes.

### Added

- The scheduler (`SchedulerActor`, `cicada.scheduler`, one instance for each schedule, built with
  `Scheduler::named`): on each slot of its `Schedule` it sends a stored message to a target. The schedule, the target,
  the message and a retry policy for the delivered message are in its state (`SchedulerState::new` builds one from a
  typed ref and a message of its family), so an operator creates and edits a schedule at runtime. `Start` arms the
  chain, `Run` sends now, `Update` replaces the schedule, the target, the message or the retry policy and keeps the
  counts; pause, resume and delete are the core's control. A delivery for a slot carries the header `cicada-slot`
  (`2026-11-13T02:00:00Z`). A target that is gone, or a message it does not take, fails that run alone, and missed
  slots are skipped. Its contract is in `docs/reference/contracts/cicada.scheduler.json`; the actors guide,
  "Scheduler", has its rules. The sample service hosts it.

## 0.16.0 — 2026-11-12

A breaking release: a payload and a state hold at most 64 levels of arrays and objects (ADR 0029). A deeper value
could end a node: it overflowed a stack on its way through the check, the store or the decoder, and the process ended
without an error. No schema of the store changes, and clients need no upgrade. Nodes of 0.15.0 and 0.16.0 share a
database.

### Upgrading

1. A host that sends or stores values deeper than 64 levels makes them shallower before the upgrade. Mind the values a
   host keeps inside its own states: kept a few levels down, they may be that much less deep. No check before the
   upgrade finds such a value; it shows up as a refusal or a failed turn after it.
2. After the upgrade, an actor whose turns fail with `State cannot be stored: The state is nested deeper than 64
   levels` gets a shallower state from its handler, or is deleted and created again, which drops its mailbox and its
   children and tells its watchers `Stopped`. Dead letters that hold a letter whose payload is deeper than 61 levels
   discard that letter (`Discard` with its `messageId`); a supervisor whose state holds a child state deeper than 61
   levels or a start payload deeper than 60 is deleted and created again with a shallower state. "Upgrading" in the
   operations guide has the details, also for a topic.

During a rolling deploy a node of 0.15.0 still takes a deeper value, and a client that repeats such a send to a node of
0.16.0 gets `400`, not the answer to a repeated send: the limits are checked before the repeated id.

**Chorus** keeps the output of a task three levels into the state of a workflow (`steps`, a list of steps): from this
release on, a task output deeper than 61 levels fails the turn of the workflow that would keep it. Check how deep the
outputs of its users' tasks can be, and bound them before they reach the state.

### Changed

- **BREAKING** A payload and a state are at most 64 levels deep (`cicada::runtime::limits::MAX_DEPTH`): `{"a": {"b":
  1}}` is 2 deep, a scalar 0. A deeper value is refused like every other value beyond a limit: `OpError::Invalid` from
  outside a turn, `TurnError::Invalid` at the call in a turn (by a typed ref and as raw JSON), and `400` over HTTP,
  before the repeated id and the schema check; a turn whose new state is too deep ends its message `failed` with the
  cause `handler`, and keeps the stored state. The error names the payload or the state and the limit: `The payload is
  nested deeper than 64 levels`.
- **BREAKING** Over HTTP a payload or a state of 65 to 126 levels is `400`, where it was checked against its schema
  (`202` or `422`).
- **BREAKING** for code that matches `RetryResult` exhaustively: an operator's retry checks the stored payload too. A
  payload deeper than 64 levels, stored before 0.16.0 or a `Failed` about a payload at the limit, is the new
  `RetryResult::TooDeep`, over HTTP `409 message-not-retryable`, and nothing is written; a bulk retry skips it and does
  not count it. Without the check a retried `Failed` would grow a level with every failure.
- The error of a new state that a check refuses (`null`, a NUL character, too deep) starts with `State cannot be
  stored:`, where it said `State cannot be encoded:`. A state that does not encode still says `State cannot be
  encoded:`.
- The check of a payload or a state finds a NUL character and measures the depth in one walk, which stops at the first
  level beyond the limit, so it refuses a value of any depth with an error. Nothing after it meets a value deeper than
  64 levels, except a `Failed` that the store writes, which holds the payload of the failed message one level down.
- Values stored before are delivered and decoded as before: only what is written is checked. A turn that writes such a
  state back fails.
- The ready-made actors do not change, and neither do their contracts. As they hold values three or four levels down,
  a letter keeps a payload of at most 61 levels (a deeper one fails the turn of the dead-letters actor that would
  record it, and no letter is recorded), a `Publish` a payload of at most 62, and a supervisor a child state of at most
  61 and a start payload of at most 60.

### Added

- Every view of a value written from this release on can be read back over HTTP: it is at most 69 levels deep (a page
  of `GET /outcomes` that holds a `Failed`), which every JSON parser that allows 128 reads. The HTTP guide says how deep
  each view is, and that System.Text.Json and Json.NET stop at 64 by default.
- The core guide names what the limit leaves to the host: a `serde_json::Value` built in code too deep for its own drop,
  serde's decoder of an untagged enum that holds itself, whose time doubles with every level of a value that does not
  decode, and the stack that the decoder of a type with large fields needs in a debug build. The operations guide names
  the memory that reading a body takes, up to about 90 times its size, and how to bound it.

## 0.15.0 — 2026-11-12

A breaking release for a few types: a message schema holds every definition it refers to, whatever its name, and a
reference to a family that holds itself accepts any value. The contracts of the types that are hit change; every other
type keeps its contract byte for byte. No schema of the store changes, and clients need no upgrade. A system without a
type that is hit can deploy it rolling: nodes of 0.14 and 0.15.0 share a database.

### Upgrading

1. After the dependency is raised to 0.15.0 and before any node is deployed, run the contract snapshot tests of every
   type (`assert_contracts_match`) against the snapshots of 0.14.0 (0.14.1 makes the same contracts). A snapshot that
   changes names a type that is hit. Without snapshots, a node of 0.15.0 that hosts such a type refuses to start
   against the registration of the release before, with a `ContractConflict`.
2. For such a type, follow "Changing a contract" in the operations guide: a versioned type name, or a stop of the world
   that stops every node that hosts it, deletes its actors and then its registration (`DELETE /types/{name}` answers
   `409` while an actor of the type exists).

### Changed

- **BREAKING** for a type that is hit: its message schemas change, so its contract hash changes, and the node follows
  "Changing a contract" in the operations guide. No other type changes. Three kinds of type are hit
  (`docs/guide/core.md`, The contract of a type):
  - A message whose schema reaches a type whose name a reference escapes, at any depth (a field of that type, or a
    field of a type `A` that holds one): a name with a space, `/`, `~`, `<`, `>`, another character outside the safe
    set of an address, or a letter that is not ASCII, from `#[schemars(rename)]`, a container `#[serde(rename)]` or the
    Rust name (`Größe`). Its message schema lacked the definition, so the door did
    not check that message type (it warned that the schema cannot be used) and `assert_message_sample` failed with
    "cannot be used". The schema now holds the definition, and the door checks the message type.
  - A family that holds itself (a message `Batch { items: Vec<Msg> }`). schemars refers to it with `"$ref": "#"`, which
    in the schema of one message type meant that message, so the door refused valid nested messages. There the
    reference now accepts any value (`true`), and the decoder checks the nested messages: at the door of a node that
    hosts the type, and in the turn on every node. The schemas of the other message types do not change.
  - A hand-written schema with a reference of several segments (`#/$defs/Line/properties/sku`): its message schema now
    keeps the definition `Line`.
- A reference to a definition is read as RFC 6901 reads a JSON Pointer in the fragment of an address: percent-decoded,
  split at `/`, with `~1` and `~0` unescaped. The name of the definition is its first segment.

### Fixed

- A newtype variant of a type whose name a reference escapes kept the node from starting ("must be an enum with
  `#[serde(tag = "type")]`"). It starts now, with its first contract: nothing of it was registered, so nothing breaks
  for it.
- A newtype variant whose definition the schema of the family does not hold, which only a hand-written schema can have,
  is an error that names the variant and the definition, instead of "must be an enum with `#[serde(tag = "type")]`".
- A newtype variant whose reference points inside a definition (`#/$defs/Line/properties/sku`, hand-written schemas
  only) is an error that names the variant and the reference. Inlining the whole definition would make the door
  stricter than the decoder; such a family did not start before 0.15.0 either.

### Added

- `sample-service/tests/contract-texts.json`: the SHA-256 of the text of each contract of the examples, the ready-made
  actors and the sample service, descriptions included. A test fails when one differs; `CICADA_UPDATE_CONTRACTS=true`
  rewrites the file.

## 0.14.1 — 2026-11-12

A release of the docs (ADR 0018, its last step): one guide per layer, references that a test keeps current, a table of
the tests behind each guarantee, and checks of the links between the docs. Nothing changes for a host: no code
behaviour, no public API, no guarantee, no wire format and no schema. Nodes of 0.14.0 and 0.14.1 share a database.

### Upgrading

Nothing to do. A host that built with warnings for a missing doc comment of its own is not affected: the lint is set in
the workspace of Cicada and reaches only its crates.

### Changed

- The README is an overview: what Cicada is, the layers with their crates, a quick start on `App`, how to use a
  release, and a table of the docs. Its text moved, by layer, into four guides in `docs/guide/`:
  - `docs/guide/core.md`, the core (`cicada`, `cicada-test`, `cicada-otel`): actor types, child actors, watches,
    control effects, opening a store and running a node with `NodeConfig`, retry, the claim limit, message persistence
    and causes, timers, observers and OpenTelemetry, testing with `TestActors`, contract snapshots and state samples,
    and the examples;
  - `docs/guide/http.md`, HTTP and the client (`cicada-axum`, `cicada-client`): mounting the routers in an axum
    service, the client, the HTTP API and the schema check;
  - `docs/guide/app.md`, the app (`cicada-app`): `App` with `serve`, `worker`, the flags and variables, the command
    line and the terminal UI, and the sample service; it links to the operations guide;
  - `docs/guide/actors.md`, the ready-made actors (`cicada-actors`): the supervisor, dead letters, the topic and
    `Schedule`.
- The table of the ADRs and the design questions moved from the README to `docs/adr/README.md`, where a change adds
  its ADR's row from now on; the design notes and the known limitations moved to `docs/architecture.md`.
- "Building and testing" in the README keeps four commands. The rest now lives only in [AGENTS.md](AGENTS.md): the
  test of `cicada-app` alone, clippy, the long randomised run (`PROPTEST_CASES`), that the PostgreSQL tests are
  skipped without `CICADA_PG_URL`, the conformance suite, and that CI builds `cicada` and `cicada-app` with each
  feature alone.
- The operations guide, the architecture, `AGENTS.md`, the rules of `openspec/config.yaml` and the proposal of
  `value-depth-limit` point into the guides instead of the README.
- The contract snapshots of the ready-made actors moved from `crates/cicada-actors/tests/contracts` to
  `docs/reference/contracts/`, and their test compares each as text, descriptions included, where it compared hashes:
  a reworded doc comment fails it too, and `CICADA_UPDATE_CONTRACTS=true` rewrites a file that differs in any way.
- `missing_docs` is an error in the workspace lints, so a public item without a doc comment fails `cargo build`, not
  only clippy in CI.
- Every spec in `openspec/specs/` has a real Purpose, so `openspec validate --specs --strict` passes.

### Added

- Every Rust block of the four guides is a doctest of `cicada-examples` (`CoreGuideDoctests`, `HttpGuideDoctests`,
  `AppGuideDoctests`, `ActorsGuideDoctests`), as the blocks of the README and the operations guide are.
- `docs/reference/cli.md`: the help of the plain `cicada` binary and of every command and subcommand, with the terminal
  UI, and of `serve` and `worker`. A unit test of `cicada-app` walks the tree of the command line, renders each help
  with a fixed name, fails when the file differs and rewrites it with `CICADA_UPDATE_CLI=true`. It runs with the
  feature `tui`: in `cargo test --workspace`, or with `cargo test -p cicada-app --features tui`.
- `docs/guarantees.md`: a row for each of G1–G6 and S1–S10 with the tests that prove it. A test of `cicada-examples`
  (`examples/tests/docs.rs`) fails when a guarantee of the architecture has no row, a row names no test, or a named
  file holds no function of that name.
- The same test file checks the relative links of every Markdown file of the repository outside `target` and
  `openspec/changes/archive`: a link to a file that does not exist, or with an anchor that names no heading of its
  file, fails it. Links to the web are not checked.

## 0.14.0 — 2026-11-12

A breaking release: the ready-made actors (ADR 0018, ADR 0028). The new crate `cicada-actors` replaces
`cicada-extras` with a supervisor, dead letters and a topic, each an ordinary actor on the public API under a fixed
type name. A `Failed` says why its message failed, and a turn can create an actor by its address. No schema of the
store changes, but the schema of `Failed` does, so this is not a rolling deploy for a system that has a type that
watches, or dead letters.

### Upgrading

1. Replace `cicada-extras` by `cicada-actors`. `Schedule` keeps its name (`cicada_actors::Schedule`). Drop
   `FailureWatcher`: a watch replaces it (step 3).
2. A type that watches: its contract changes with `Failed`. Let it handle the notifications in its mailbox (a `Failed`
   of 0.13.0 has no cause, and a watcher of 0.14.0 cannot decode it), then follow "Changing a contract" of the
   operations guide for it. A handler that builds a `Failed` by hand adds the cause.
3. Dead letters: their contract changes too, and their letters are lost.
   1. Save the letters if they matter: `cicada get actor cicada.dead-letters/_ -o json`.
   2. Stop every node. While a node of 0.13.0 runs, its `FailureWatcher` creates the actor again after it is deleted.
   3. Start one node of 0.14.0 that does not host the type (`serve --types none`). Delete the actor and then the
      registration: `cicada delete actor cicada.dead-letters/_`, `cicada delete type cicada.dead-letters`. A node that
      hosts the type refuses to start until that is done.
   4. Start the other nodes, create the actor again and set its watch on `*`
      (`cicada create watch --target '*' --watcher cicada.dead-letters/_`).
4. A supervisor and a topic are new; nothing moves. They watch, so create them only when no node of 0.13.0 is left.

The operations guide, "Upgrading", has the same steps with more detail.

### Changed (breaking)

- A new crate `cicada-actors` (layer 3) replaces `cicada-extras`. It uses only the public API of the layers below.
  `FailureWatcher`, which polled the failed outcomes on a timer, is gone: dead letters are told of a failure by a watch,
  in the transaction of the failure. `CrashLoopGuard` went with 0.11.0; the claim limit replaces it.
- A `Failed` says why its message failed: its new field `cause` (`cicada::FailureCause`, kebab-case on the wire) is
  `handler`, `node`, `refused`, `timeout`, `message`, `state`, `commit` or `claim-limit`. Every failed message has
  exactly one; the node decides it where it decides that the message fails, by the table in the architecture. A failed
  read of the store is `node`, also when a handler passes it on or wraps it, so that an outage of the store restarts no
  healthy child. The schema of `Failed` is part of the contract of every type that watches, so each such type gets a
  new contract. `TurnOutcome`, which an observer gets, does not change.
- The dead letters have a new contract and live in `cicada-actors`: the ref `DeadLetters` has a name
  (`DeadLetters::default()` is `cicada.dead-letters/_`), `RecordFailure` is gone (the actor takes `Failed` and
  `Stopped`), `Redrive` and `Discard` take `messageId`, and the state keeps the letters by the id of the failed message,
  each with the sender, the error, the cause, the attempts, the time it was recorded (`recordedAt`) and the `seq` of its
  notification, which orders letters recorded at the same time. `DeadLettersActor::with_capacity` returns a
  `CapacityError` in place of a `String`.
- The sample service hosts the three ready-made actors, creates `cicada.dead-letters/_` and its watch on every type at
  the start, and no longer reads `FAILURE_WATCHER_INTERVAL`; `Sample` has no `watcher`, and the type `Watcher` is
  gone.

### Added

- The supervisor (`SupervisorActor`, `cicada.supervisor`): it starts the children of its state, each in a turn of its
  own and tried again for 63 seconds, creates them as its own children and watches them. It restarts a child whose
  message failed with the cause `handler` or `timeout`, in one commit (delete, create, start message, `Restarted` to
  itself), once for one incident, as told by the order of its own mailbox; a restart empties the mailbox of the child.
  It gives up on a child whose state cannot be read (`state`), and does nothing for the other causes. After too many
  restarts (3 in 60 seconds by default) it gives the child up and fails a message of its own as a handler does, so that
  a supervisor above restarts it; a child it cannot start or read fails a message that is refused for good. A child
  that stops itself or that somebody deletes is forgotten. `StartChild`, `Restarted` and `Escalate` count only from
  the supervisor itself, and a `Failed` or a `Stopped` only when the store wrote it as a notification.
- Dead letters (`DeadLettersActor`, `cicada.dead-letters`): told of failed messages by a watch, with a capacity
  (1,000 by default), `Redrive` (once; it records the id of the new message, or why nothing was sent) and `Discard`.
  Its own failures are no letters, and neither is a `Failed` that is not a notification.
- The topic (`TopicActor`, `cicada.topic`): `Subscribe`, `Unsubscribe` and `Publish`; each publish is delivered to each
  subscriber in a turn of its own, with the correlation id of the publish. A subscriber that is gone fails its own
  delivery and is dropped through the topic's watch on itself, never for a `Failed` that is not a notification; a
  delivery that is refused at the call fails for good and keeps the subscriber; one whose read of the store fails is
  tried again.
- `StoredMessage`: a message an actor keeps to send later, a type name and a JSON payload, built from a typed ref
  (`StoredMessage::for_ref`), so that a message of the wrong family does not compile; `Child::start` checks its start
  message the same way. `TopicMsg::publish` takes a message of any family: a value without serde and a JSON Schema does
  not compile, and one that is not a message family is refused with `EncodeError`.
- `Turn::create_raw` and `Turn::create_child_raw`: a create by address with a JSON state, for a turn that does not
  know the type when it is compiled. A type that is not registered is `TurnError::Invalid`, a failed read of the
  registry `TurnError::Store`; a node that hosts the type refuses an address or a state it cannot read.
- The contracts of the three actors are pinned by snapshots in `crates/cicada-actors/tests/contracts`, and sample
  checks cover what their helpers and the actors write.
- ADR 0028 records the cause in a `Failed`, how a supervisor tells the lives of a child apart and how it escalates, and
  that a stored message holds no address.

## 0.13.0 — 2026-11-12

A breaking release: the app layer (ADR 0018, ADR 0027). The new crate `cicada-app` turns a set of actor types into a
binary with `serve`, `worker` and the operator commands, configured by flags and `CICADA_…` variables:
`App::new().host(actor).run()`. The crate `cicada-cli` goes into it. No schema of the store and no wire format
changes; nodes of 0.12.0 and 0.13.0 can share a database.

### Upgrading

1. A host may replace its own start-up code by `App`. Nothing forces it: the layers below are as they were.
2. Whoever installs the command line builds `cicada-app` where it built `cicada-cli`, with the feature `tui` for the
   terminal UI (`cargo install --path crates/cicada-app --features tui`). The binary is still called `cicada`.
3. A deployment of the sample service renames its variables: `PORT` becomes `CICADA_LISTEN` (and `serve` listens on
   `127.0.0.1:8080` unless it is set; the image sets `0.0.0.0:8080`), `DATABASE_URL` and `SQLITE_PATH` become
   `CICADA_STORE`, `DATABASE_SCHEMA` becomes `CICADA_STORE_SCHEMA`, `DATABASE_POOL_SIZE` becomes
   `CICADA_STORE_POOL_SIZE`, `HOSTED_TYPES` with its groups becomes `CICADA_TYPES` with type names, and `NODE_ID`,
   `CONCURRENCY`, `LEASE_TTL`, `HEARTBEAT_INTERVAL`, `POLL_INTERVAL`, `SHUTDOWN_GRACE_PERIOD` and `MAX_TURN` get the
   prefix `CICADA_`. `API_TOKEN`, `FAILURE_WATCHER_INTERVAL` and the variables of OpenTelemetry stay. For this release
   a node of the sample refuses to start while one of the old variables is set, and the error names the new one. The
   image runs `serve`.

### Changed (breaking)

- The crate `cicada-cli` goes: its command line moves into `cicada-app`, which still builds the binary `cicada` with
  the operator commands. The terminal UI is the feature `tui` of `cicada-app`, off by default: without it the binary
  has no command `tui` and builds neither `ratatui` nor `crossterm`. Whoever used `cicada-cli` as a library uses
  `cicada-app`, whose public API is `App`, `AppError`, `Env` and `node_command`.
- The help, the usage errors and the hints of the command line name the binary as it was called
  (`myapp config set-context`, not `cicada config set-context`). A command line that cannot be used exits with code 2,
  as clap's errors did, and every other error with code 1.
- The sample service runs on `App`: its variables are those of `cicada-app` (see Upgrading), it picks its types by
  their names with `--types` in place of the groups of `HOSTED_TYPES`, its `GET /` names the node and its types but no
  longer the store or the groups, and its `main` needs a command (`serve`).

### Added

- `cicada-app` (layer 2): `App::new().host(actor).run()` gives a binary with `serve` (the node, the HTTP API at the
  root and a public `/ready`), `worker` (the node, no HTTP) and the operator commands of `cicada`, which always go over
  HTTP. A binary without hosted types has neither `serve` nor `worker`, so the plain `cicada` binary never serves.
- The store from `--store` or `CICADA_STORE`: `postgres://…` or `postgresql://…`, `sqlite:FILE`, or the path of a
  SQLite file. Another value with `://`, or one that starts with `postgres:`, is refused and never printed, as it may
  hold a password. `--store-schema`, `--store-pool-size` (by default the larger of 20 and the concurrency plus 4) and
  `--retention`, each with a variable `CICADA_…`. On PostgreSQL, `serve` and `worker` wait about a minute for a store
  that answers "unavailable": a try can take seconds, so the wait can be longer, and a wrong password is tried again
  like an unreachable database. The stores are the features `sqlite` and `postgres` of `cicada-app`, none on by
  default; a store whose feature the binary was built without fails the command and names the feature. A usage error,
  of clap or of the settings, hides the password of an address it quotes, from a flag, a variable or an argument
  (`postgres://user:***@host`); it leaves alone a raw password with `/`, `#`, `?`, a quote or a space, an address
  without `//` (`postgres:u:pw@h`) and the libpq form (`host=h password=…`).
- `serve` listens on `127.0.0.1:8080` unless `--listen` (`CICADA_LISTEN`) says otherwise: `App` has no
  authentication of its own. `--types` (`CICADA_TYPES`) picks the types of a node: `all`, type names with commas, or
  for `serve` `none`. The settings of the node have a flag and a variable each (`--node-id`, `--concurrency`,
  `--lease-ttl`, `--heartbeat-interval`, `--poll-interval`, `--shutdown-grace-period`, `--max-turn`,
  `--max-lost-claims`); a flag wins over its variable, the variable over `App::node_config`, and that over the default.
  A duration is `250ms`, `5s`, `7d` or ISO 8601.
- `App::http` lets the host change the HTTP side (its layer, its routes); `/ready` is answered outside its router.
  `App::on_start` runs after the node started; its error stops the node and fails the command. `App::observe` adds an
  observer, `App::version` sets what `--version` prints (`cicada-app <version>` without it; the plain binary prints
  `cicada <version>`).
- `serve` starts in order (the store, the address, the routes, the node, `on_start`, then `Listening on
  http://<address>` on the output) and stops in good order: the node first, while the API keeps answering and `/ready`
  answers `503`, then the HTTP server, whose requests still open get 5 s before they are cut off, then the store.
  `serve` and `worker` refuse `--context`, `--server`, `--token` and `-o`, so that `serve --token` cannot look like
  protection. `run` sets up logging and watches SIGTERM and SIGINT only for `serve` and `worker`; `run_async` does the
  same on the caller's runtime, and `run_with` takes the arguments, the environment, the output and the stop from its
  caller. `node_command` says whether arguments would start a node.
- CI checks `cicada-app` with no feature and with each feature alone, runs `cargo test -p cicada-app` (without the
  terminal UI), and checks that it builds neither `ratatui` nor `crossterm` without `tui`.
- `cicada-app` depends on `http-body` (already in the tree through axum) and turns on clap's feature `string`.
- ADR 0027 records where the app layer departs from ADR 0018 and the names of its flags and variables.

### Fixed

- `cicada config` commands write through a config path that is a symlink: the file it points to gets the new text, with
  mode 0600, a relative link is read from the folder of the link, a target that is not there yet is created, and the
  link stays a link. They replaced the link with a regular file before.

## 0.12.0 — 2026-11-12

A breaking release: the schema check at the HTTP door (ADR 0018, ADR 0026). A send and a create over HTTP are checked
against the registered JSON Schema of their type on every node, whether or not the node hosts the type, so whether a
bad payload is refused no longer depends on the node a client reaches. No schema of the store changes; nodes of 0.11.0
and 0.12.0 can share a database, and during a rolling deploy a node of 0.11.0 still answers as before.

### Upgrading

1. Before the nodes are upgraded, add `cicada_axum::assert_message_sample` and `assert_state_sample` to the tests of
   each type, with what the type itself serialises and with what clients send over HTTP.
2. A sample that fails only the schema shows a type whose schema and serde disagree. When it is a form that only some
   clients send (a field under its `#[serde(alias)]`), stop sending it. When it is what the type itself writes (a field
   with `#[serde(with)]` and no `#[schemars(with)]`), the schema is wrong: making it right changes the contract of the
   type, so follow "Changing a contract" in the operations guide. There is no switch that turns the check off.
3. A client that sent such a form to a node that hosts the type, or anything that does not match its schema to a node
   that does not, now gets `422` where it got `202` (or `201` for a create). Clients need no upgrade.

### Changed (breaking)

- A payload or a state that serde accepts and the schema refuses is refused over HTTP from now on, by every node: a
  field under a `#[serde(alias)]`, a form that only a hand-written `Deserialize` takes, a payload that repeats `"type"`
  for a family that denies unknown fields (the decoder drops the key, the schema does not allow it). A node that does
  not host a type refuses what it accepted until now. A type whose schema refuses what the type itself writes gets
  `422` for every send of the typed client; it needs a right schema, which is a contract change.
- The status stays `422`, as for a payload that did not decode, where ADR 0018 said `400`: in this API `422` is what a
  client sent that the system cannot take, and `400` a request that cannot be read (ADR 0026).
- `POST /actors/{type}/{key}/messages` checks the payload against the schema of its message type, and
  `PUT /actors/{type}/{key}` the state against the state schema of the registered contract, on every node. A refusal is
  `422 invalid-payload` or `422 invalid-state` and stores nothing. Its detail names no place and quotes nothing of
  the value: `Payload of 'Add' does not match the registered schema; GET /types/counter has it`, or `State does not
  match the registered schema; …`, the same on every node. The check asks only whether the value matches, and after
  a refusal nothing else runs, so a refusal by the schema costs time and memory in proportion to the size of the
  request, whatever the type. A node that hosts the type no longer gives the decoder's reason for a payload or a state
  that the schema refuses (`Payload of 'Add' cannot be decoded: …` until now): it decodes only what the schema accepts,
  as serde's decoder is not linear for every type. The sample checks name the first place that does not match. A
  detail is cut at 2,000 characters (`MAX_REFUSAL_DETAIL`) and then ends with ` … (cut)`, as the reason of the decoder
  may quote the value; a decoder's detail had no limit before.
- Every payload and state is checked on a thread of its own with a stack of 64 MiB (address space; only the pages the
  check touches are used), so that the validator's recursion over a type that refers to itself, up to the 126 levels
  that the JSON parser of a request lets through, cannot overflow the stack of a thread of the runtime. The thread
  costs about 30 µs a check.
- A send that repeats the id of a message that is pending, or whose outcome is still shown, is answered as a repeat
  before it is checked, as before. One whose outcome its retention hides is checked first.
- Formats are not asserted (`format` is a note, as draft 2020-12 has it), the check loads nothing from outside the
  schema (no file, no network), and a schema that the validator cannot compile is not enforced: the door lets the
  request through and logs a warning once per schema. JSON that code sends (`turn.send_raw`,
  `ActorSystem::send_message`) stays unchecked.

### Added

- `ActorSystem::send_message_checked` and `ActorSystem::create_actor_checked` take a `SchemaCheck` from their caller
  (`cicada::schema::SchemaCheck`, `check(schema, value)`, true when the value matches) and run it where a hosting node
  decodes: after the repeated id, the registered type and the message type, and for a create after the `null` check and
  before the address and the decoder, so that a state that does not match gets the same answer on every node; a node
  that hosts a singleton answered `invalid-address` for a create of another name with a bad state, and answers
  `invalid-state` now. Its refusal is `SendResult::InvalidPayload` or `CreateActorResult::InvalidState` with "… does not
  match the registered schema; GET /types/… has it", and nothing else runs. `send_message` and `create_actor` are these
  with a check that accepts everything. The core has no validator.
- `cicada::runtime::MAX_REFUSAL_DETAIL` (2,000): the most characters of the detail of a refused payload or state; a
  longer one, such as a decoder's reason that quotes the value, is cut and ends with ` … (cut)`.
- `cicada_axum::assert_message_sample::<M>(&sample)` and `assert_state_sample::<S>(&sample)`: a sample must pass the
  registered schema and decode as the type, or the test fails, saying which of the two refused it and why, for the
  schema with the first place that does not match (which the door does not name; it can be slow for a deep value of a
  type with several shapes). A schema that the validator cannot use fails too.
- `cicada-axum` depends on the JSON Schema validator `jsonschema` 0.61 without its default features (draft 2020-12, set
  for the root of every schema; no format asserted; no fetching), with 26 crates new to the workspace; no other crate
  does.
- ADR 0026 records the check, the status it keeps, the check of a create and what the door does where a schema and
  serde disagree.

### Tests

- Sample checks for every message and state of the examples, the dead letters of `cicada-extras`, the types of the
  sample service, and `Failed` and `Stopped` in a watcher's family. Every one of them passes: no type of the
  repository changed its schema, so no contract changes.
- The end-to-end suite expects `422` from the send-only node for a payload that does not match, and keeps the failed
  delivery with an `i64` that only the decoder refuses.

## 0.11.0 — 2026-11-12

A breaking release: one turn observer in place of the plugin API, and the claim limit (ADR 0018, ADR 0025). An observer
watches the turns of a node start and end and has no say in them. A message counts its lost claims, and a node fails a
message whose turns keep dying instead of claiming it again for ever; the guarantee G4 names that limit. The store
schema goes to version 6 with a migration that is not additive, a message gains a field, and the view of a message
over HTTP gains `lostClaims`. Nodes of 0.10.0 and 0.11.0 must not share a database.

### Upgrading

1. Stop every node of 0.10.0. Then start the nodes of 0.11.0; the first one migrates the database. A node of 0.10.0
   that keeps running counts no lost claim, and on PostgreSQL its statements fail on the changed table until their
   connections are replaced. Clients of 0.10.0 keep working: they ignore the new field `lostClaims`.
2. Replace `install(plugin)` by `observe(observer)`. A plugin of your own becomes a `TurnObserver`: `on_claim` becomes
   `turn_started`, `on_outcome` becomes `turn_ended` of the value it returns, and what `on_handler_error` saw is the
   error of the outcome. Code that read `Turn::attributes` has no replacement, and neither has a plugin that refused
   turns in `on_claim`: an observer has no say.
3. Remove `CrashLoopGuard`. Set `NodeConfig::max_lost_claims` if 5 is not what you want. A node that had no guard now
   has a limit.
4. Code that builds a `Message` by hand adds `lost_claims: 0`; code that builds a `NodeConfig` field by field adds
   `max_lost_claims`.
5. A watcher that matches on the error of a `Failed`: the guard's text is gone; the limit's starts with `claim limit:`.

### Changed (breaking)

- `Plugin`, `Attributes`, the three hook contexts (`ClaimContext`, `HandlerErrorContext`, `OutcomeContext`),
  `HookResult`, `TurnInfo`, `ActorSystemBuilder::install` and `Turn::attributes` are removed, with the module
  `cicada::plugin`. `HandlerFailure` leaves the public API. The start problem for a plugin that is installed twice
  goes.
- `CrashLoopGuard` and `CrashLoopError` of `cicada-extras` are removed. The core has a claim limit in their place,
  `NodeConfig::max_lost_claims`, `Some(5)` by default: a message with that many lost claims ends `failed` with the
  error `claim limit: <n> lost claims`, without running its handler and without asking its retry policy, and a watch
  sees it. A claim is lost when another claim takes its place although its turn neither committed nor gave the lease
  back. `None` turns the limit off and `Some(0)` fails the start. A node that had no guard now has a limit. `NodeConfig`
  gets a public field. G4 says that a handler runs again only when its turn ended without a commit, and that a message
  whose claims were lost as often as the claim limit allows ends `failed`, whether or not its handler ever ran.
- A message counts its lost claims: `lost_claims`, a field of `Message` (code that builds one by hand adds it) and a
  column of both stores, and `lostClaims` in the view of a message over HTTP, read as 0 when a view lacks it. The claim
  that replaces a lease that ran out, which no commit, release, cancel or purge cleared, writes it. Nothing else changes
  it, and it never goes back. The wide table of `cicada get messages` has the column `LOST`, and the facts of a message
  in the terminal UI the line `Lost claims`.
- Migration 6 adds the column `messages.lost_claims`, 0 for every message that exists, so no message starts with lost
  claims from before it. It is not additive: every node of 0.10.0 is stopped before the first node of 0.11.0 starts.
- The sample service no longer reads `CRASH_LOOP_LIMIT`; it runs with the default limit.

### Added

- The module `cicada::observer`: the trait `TurnObserver`, added to a node with `ActorSystemBuilder::observe`, any
  number of times. `turn_started` is called once a message is claimed, before anything is decoded or run, with the
  actor, the message as claimed and the store time of the claim (`TurnStart`), and returns an `ObservedTurn`, whose
  `turn_ended` is told the committed outcome and the messages the commit sent (`TurnEnd`) once the commit succeeded,
  also the `failed` that the node committed in place of a rejected or refused commit. A value dropped without that call
  means that the node saw no commit of the turn succeed. `()` is an `ObservedTurn` that is told nothing; an `Arc` of an
  observer is an observer. The methods are plain functions, not async. Observers are called in the order they were
  added; a panic in one is caught and logged, and the turn goes on as if that observer were not there. A message that
  the claim limit fails is told to the observers after its commit, start and end together.
- A node gives back a claim whose answer arrives after the local deadline of its lease, without calling an observer
  or running anything, so that a slow store costs the message no lost claim. Before, the turn was dropped at once and
  its lease left to run out. A claim that arrives with less than one heartbeat of its lease left is renewed at once
  instead of one heartbeat later, after its deadline.
- ADR 0025 records the claim limit, what counts as a lost claim and why a release does not.

### Telemetry

- `ActorTelemetry` of `cicada-otel` is an observer: `ActorSystem::builder(store).observe(ActorTelemetry::global())`.
  Its spans, attributes and metrics stay.
- A turn that ends `failed` or is rescheduled now always has an `exception` event with the error, written from the
  outcome. A failure that is not the handler's (a rejected commit, a message or a state that cannot be decoded, a
  timeout, the claim limit) used to set the error status of the span without an event; now it writes the event too, so
  telemetry shows more `exception` events than before. A handler that failed in a turn whose commit then does not get
  through leaves a span that is `abandoned` and has no `exception` event; the event used to be written when the handler
  failed, before the commit.
- The span of a turn whose state cannot be decoded starts at the claim, like every other span.
- The `exception.message` of an `exception` event is the error of the outcome. For a timeout that is `timeout`; it used
  to be `timeout: the turn exceeded its maximum duration of PT…`, with the duration.

### Headers of a send

- A header that an observer adds never fails a send of the handler. One that the limits of a message refuse (a name of
  more than 200 or a value of more than 4,000 characters, or a NUL character) is left out when it is added, with a
  warning. A send takes its own headers first and then those of the observers, in the order of their names, as long as
  the message stays within 64 headers; the ones that do not fit are left out of that message, with a warning, and a
  trace breaks at that message. A header of a plugin used to count towards the limits, and over a limit the handler's
  send failed. A header that a send sets itself still keeps its value, and of two observers the one added later wins.

### Internal

- The statements of both SQL stores name the columns they read; none reads with `*`. On PostgreSQL a statement that a
  connection has prepared then keeps working when a later migration adds a column, and on SQLite sqlx no longer crashes
  its worker in that case, so such a migration can be additive again. A test per store adds a column with a default to
  every table under an open store.
- New conformance cases for the count of lost claims on all three stores, upgrade tests from schema version 5, the
  randomised comparison of the stores compares the count (155 of 400 generated lists reach such a claim), and the
  simulation of nodes under faults runs its nodes with a claim limit of 2 and checks that a message fails at the limit
  only after two lost claims and without a handler run for that claim. Its scenarios have outages, renewals that fail
  in a row on every node, so that they reach the limit.

## 0.10.0 — 2026-11-12

A breaking release: control effects (ADR 0018, ADR 0024). A turn can pause, resume, purge and delete another actor, in
the same commit as its own state and its other effects, with the meaning these actions have for an operator. To restart
an actor, a turn deletes it and creates it again. The commit gets new parts, so the guarantee G2 changes, and G1 and S7
get clearer words. No schema and no contract changes.

### Upgrading

1. Nothing to do for the store: there is no migration, and nodes of 0.9.0 and 0.10.0 can share a database. The effects
   are applied by the commit of the node that runs the turn; an actor on a node of 0.9.0 is paused or deleted as it
   would be from outside.
2. Nothing changes for a turn that does not use the new calls, and clients need no upgrade.

### Changed (breaking)

- A turn can pause, resume, purge and delete another actor, named by a typed ref or an address. Each is buffered like a
  send and applied by the turn's commit, together with the turn's other effects or not at all. G2 names the control of
  other actors among the parts of a commit that happen all together or not at all. G1 says what an instance is: one
  life of an address, from its create to its removal; a handler of an earlier life may still run for a moment after
  the actor was deleted and created again, and it commits nothing. S7 says that a commit can end the pending messages of
  another actor, by a purge or a delete. The sentence on leases is exact: a lease ends only with its turn or with its
  actor.
- A commit applies, in this order: the watches of the turn, the outcome, the cancels, the deletes, the creates, the
  purges, the pauses and resumes, the sends, the state, the release of the lease and last the notifications. Deletes
  before creates give the restart; creates before pauses let a turn create an actor that starts paused; purges before
  sends let it empty a mailbox and put a first message into it.

### Added

- `Turn::pause`, `resume`, `purge` and `delete` for a typed ref, and `pause_at`, `resume_at`, `purge_at` and
  `delete_at` for an address. Each means what the call from outside a turn means. A delete removes the actor, its
  mailbox and its descendants, voids a turn running on one of them (it commits nothing, and its message ends `purged`)
  and tells their watchers with a `Stopped` whose `by` is the turn's actor and whose `causedBy` is the turn's message:
  `deleted` for an actor the turn names, `parent` for a descendant, `stopped` for the turn's own actor when it stops in
  the same turn. No effect writes another actor's state.
- An effect on an actor that does not exist does nothing and does not fail the commit; a send to an actor that the turn
  deletes and does not create again still fails the turn's message. A restart of an actor that is not there only creates
  it and tells no watcher. A turn may control any actor, not only the ones it created.
- A turn cannot delete its own actor (`TurnError::Invalid` at the call; it stops itself) or create and then delete one
  actor (a restart is a delete, then a create); a delete of one of its ancestors fails its message and removes nothing.
  It may pause, resume and purge its own actor. Of a pause and a resume of one actor, the last call stands; the same
  effect twice is applied once.
- The node logs each control effect of a commit it saw succeed, at the info level, with the acting actor, the effect
  and the target (`Turn of … for …: delete …`), and wakes its dispatch loop after it, so that a resumed actor and
  a notified watcher are handled at once on every store. On PostgreSQL a resume by a commit wakes the nodes of the
  type.
- ADR 0024 records the rules and why a restart is not the forced release that ADR 0015 refused: the message of the turn
  that loses its actor ends `purged` and is never handled again.

### Internal

- The stores apply the effects in all three backends and pass new conformance cases, among them two races run 50
  times: two actors that restart each other's neighbours while a third sends to them, and a restart of an actor that is
  not there while another caller creates it. On PostgreSQL the controlled actors and the watchers of each deleted actor
  join the ordered lock of the commit, a delete of an ancestor is found by walking the parents up, a restart keeps the
  actor's row and resets it (so a transaction waiting for that row finds the new actor), and for an address that is
  absent the row that holds the lock is the create.
- The randomised comparison of the stores builds pauses, resumes, purges, deletes and restarts in its commits, and the
  simulation of nodes under faults has an actor that restarts another.

## 0.9.0 — 2026-11-12

A breaking release: watches (ADR 0018, ADR 0023). An actor can watch another actor, the actors of a type, or every
actor, and is told with a message in its mailbox when a message to a watched actor ends `failed` and when a watched
actor goes away, in the transaction of that event. A failed message can now cause messages, so the guarantees G2 and G4
change, the store schema goes to version 5 with a migration that is not additive, and a message gains a field. Nodes of
0.8.0 and 0.9.0 must not share a database.

### Upgrading

1. Stop every node of 0.8.0, then start the nodes of 0.9.0; the first one migrates the store to schema version 5. A
   node of 0.8.0 that opens the migrated database refuses it, but one that is still running does not notice: a message
   that fails there tells no watcher, and an actor it removes keeps its watches. Rolling back the code needs a database
   from before the migration, as for every schema version.
2. Nothing changes for an actor that nobody watches.
3. Code that builds a `Message` or a `MessageView` by hand names the new field `notification` (`false`).
4. A type that starts to watch adds the variants `Failed(cicada::Failed)` and `Stopped(cicada::Stopped)` to its message
   family, so its contract changes: upgrade the nodes that host it as the operations guide says under "Changing a
   contract". A family that has a variant `Failed` or `Stopped` of its own renames it first.
5. A host that runs `FailureWatcher` (`cicada-extras`) keeps it until `cicada-actors` replaces it with a watch.
6. `ActorClient` users need not be upgraded together with the nodes: a client of 0.8.0 ignores the new field
   `notification` of a message's view. Watches over HTTP need a client of 0.9.0.

### Changed (breaking)

- When a message to a watched actor ends `failed`, or a watched actor stops or is deleted, the same transaction puts
  one notification into the mailbox of each watcher: a `Failed` or a `Stopped`, one per watcher and actor, named after
  the id of the event (`<event>.0`, `<event>.1`, …) in the order of the actor and then of the watcher. A failed message
  can now cause messages: G2 and G4 name the notifications (they are written with their event or not at all, and each
  once), and S2 says that a failed commit, a stop and a delete write theirs with them. A watcher that does not exist,
  or that the same event removes, gets nothing; a notification never fails the commit of the watched actor, and one
  that fails tells nobody, so two actors that watch each other cannot loop.
- An appended migration (version 5) adds the table `watches (target, watcher)` with an index on `(watcher, target)` and
  the column `messages.notification`, in both stores; no existing message is a notification. A node of 0.8.0 refuses
  the migrated database, and one that keeps running would write no notifications, so every old node is stopped first.
- A message has the field `notification`, which only the store sets: `Message`, `MessageView` (over HTTP always
  written) and the envelope that an outcome keeps, where an older envelope without it reads as `false`. A sender cannot
  set it: a message of the type `Failed` that a client sends is an ordinary message, and its failure tells the
  watchers.

### Added

- `cicada::Failed`, `cicada::Stopped` and `cicada::StopCause`: the notifications, with fixed JSON Schemas that a
  snapshot test pins. A `Failed` holds the actor, the failed message's id, type, payload, correlation id and sender, the
  error and the attempts; a `Stopped` the actor, the cause (`stopped`, `deleted`, `parent`) and `by`, the actor whose
  turn removed it (`null` from outside a turn). `correlationId`, `from` and `by` are always written.
- `cicada::WatchTarget`: one actor (`type/key`), the types under a prefix that ends at a dot (`billing` matches
  `billing` and `billing.invoices`, not `billings`), or every type (`*`); a text that is none of them is refused. A
  watch on one actor tells of its failures and its going away, a watch on a type or `*` of failures only.
- `Turn::watch` and `Turn::unwatch` set and remove the watches of a turn's own actor, applied by its commit before its
  creates and sends, in the order of the calls; `watch` fails at the call (`TurnError::Invalid`) for a text that is no
  target and for a family without both notifications. A watch survives the delete and re-create of its target, and
  removing a watcher removes its watches.
- `ActorSystem::watch`, `unwatch` and `watches`; `WatchResult` names the refusals: a watcher whose type is not
  registered, that does not exist, or whose type does not declare both notifications with the core's schemas.
- `GET /watches?watcher=&target=&cursor=&limit=` on both routers, and `PUT /watches` and
  `DELETE /watches?target=&watcher=` on the full router, with the problems `404 no-such-watch` and
  `422 not-a-watcher`; `ActorClient::watches`, `watch` and `unwatch`; `cicada get watches`, `cicada create watch` and
  `cicada delete watch`, and the column `NOTIFICATION` of a message with `-o wide`; the listing `:watches` in
  `cicada tui`, where Enter on a row opens the watcher.
- A `Failed` is kept by the `failed` rule of the failed message's retention for both of its outcomes; a `Stopped` is
  caused by the message whose turn removed the actor. The runtime wakes its dispatch loop after a failure, a stop and a
  delete, and PostgreSQL announces a notification to the nodes of its watcher's type.
- ADR 0023 records the rules of a watch. The randomised comparison of the stores sets and removes watches, and the
  simulation under faults has a watcher and checks that every failure of a watched actor is told exactly once.

### Fixed

- The conformance case `s7_release_expiry_and_lost_commits_keep_the_message_pending` no longer depends on a lease of
  0.8 seconds holding on PostgreSQL: its last claim takes a long lease, as do the other cases that claimed with the
  default lease on a real-time fixture and then needed the lease to hold. It failed once in the release workflow of
  0.7.0, on a slow runner.
- The `children` tab of an actor in `cicada tui` says `1000+` when the actor has more children than it shows, as the
  mailbox fact does. The architecture says that the message of a turn that stops ends `done`, not `purged`.

## 0.8.0 — 2026-11-11

A breaking release: child actors (ADR 0019). An actor may have a parent, the actor whose turn created it with
`turn.create_child`, and deleting or stopping an actor removes every descendant with it. The guarantee S2 changes, the
store schema goes to version 4 with a migration that is not additive, and the public types of an actor gain a field.
Nodes of 0.7.0 and 0.8.0 must not share a database.

### Upgrading

1. Stop every node of 0.7.0, then start the nodes of 0.8.0; the first one migrates the store to schema version 4. A
   node of 0.7.0 that opens the migrated database refuses it, but one that is still running does not notice: it deletes
   or stops a parent without its children, which then stay behind for good. Rolling back the code needs a database from
   before the migration, as for every schema version.
2. Use `turn.create_child` where an actor should go with its creator; `turn.create` keeps creating an independent
   actor, so nothing changes for code that does not ask for it. Switch an existing type to `create_child` for new
   parents only: an actor created with `create` stays independent, and a parent that creates it again with
   `create_child` fails its message (the commit is rejected). Start its data anew, or let the parents that created
   actors the old way finish first (operations guide, Upgrading).
3. Code that builds `ActorRecord`, `ActorSnapshot` or `ActorView` by hand adds the field `parent` (`None` for an
   independent actor). Nothing else needs a code change: `create`, `delete_actor` and `stop` compile unchanged.
4. `ActorClient` users need not be upgraded together with the nodes: a client of 0.7.0 ignores the new field `parent`
   of an actor's view. Listing children needs a client of 0.8.0.

### Changed (breaking)

- Deleting an actor (`ActorSystem::delete_actor`, `DELETE /actors/{type}/{key}`, `cicada delete actor`) or stopping it
  (`turn.stop()`) also removes every descendant (its children, theirs, and so on) in the same transaction. Their
  pending messages end `purged`, a turn running on one of them commits nothing, and `DeleteResult::Deleted.purged`
  counts the messages of the whole tree. S2 says so: `delete`, and a commit that stops, remove the instance, its
  descendants and their mailboxes together. Actors created with `create` are independent and are not affected.
- The view of an actor names its parent: `ActorRecord`, `ActorSnapshot` and `ActorView` gain the field `parent`, an
  address or `None`; over HTTP `parent` is always written, `null` for an independent actor.
- An appended migration (version 4) adds the nullable column `actors.parent` and the index `actors_parent (parent,
  address)`, in both stores; every existing actor is independent. A node of 0.7.0 refuses the migrated database, and
  one that keeps running would delete a parent without its children, so every old node is stopped first.

### Added

- `Turn::create_child(&ref, &state)` creates an actor whose parent is the actor that runs the turn, with the arguments
  and checks of `Turn::create`. A child of the same parent that exists already is left untouched; an actor that exists
  with another parent or with none is never taken over: the commit is rejected and the message ends `failed` with a
  reason that names the actor. A turn that creates one address both ways gets `TurnError::Invalid` at the second call.
- `GET /actors/{type}/{key}/children?cursor=&limit=` (on both routers), `ActorSystem::list_children`,
  `ActorClient::children` and `cicada get children ADDR` list the direct children of an actor in address order, paged;
  an unknown actor is a `404 no-such-instance`. `cicada get actor -o wide` shows the column `PARENT`.
- The terminal UI shows the parent of an actor (or none), lists its direct children in a tab `children`, opens a child
  with Enter and the parent with `P`; its question before a delete says that the descendants go too.
- The `fanout` example creates its items with `create_child`, so deleting a batch removes the items that have not
  reported yet.

## 0.7.0 — 2026-11-11

A breaking release of the API: the core is tidied (ADR 0018, its fourth step; ADR 0022). An actor definition says its
message type once and has no unhandled policy, functions of the core return named errors, a start error holds a
problem per cause, and four errors say what is wrong. No schema change and no contract change: nodes of 0.6.0 and
0.7.0 can share a database (but see step 2 for a type that said `Unhandled::Drop`).

### Upgrading

1. In every actor definition, remove `type Message = …;` and `const UNHANDLED: Unhandled = …;`. The handler takes the
   message type of the ref, as before. Generic code that named `A::Message` names `<A::Ref as ActorRef>::Message`.
2. A type that said `Unhandled::Drop`: expect `failed` for a message that cannot be decoded, where it ended `done`
   before; there is no way to opt out. Nodes of 0.6.0 and 0.7.0 end such a message differently (`done` on an old node,
   `failed` on a new one), so upgrade every node that hosts such a type together.
3. Where a function's error was handled as a `String`, print the error, or keep it as the named type of its module
   (`RetryError`, `RetentionError`, `IdError`, `MessageError`, `ContractError`, `DefinitionError`, `RequestError`).
   `runtime::limits::check`, `check_envelope` and `check_json` are no longer public.
4. Match on `StartProblem` instead of comparing texts: a contract conflict is `StartProblem::ContractConflict`, with
   the type name and both hashes. `hash_conflict_reason` is gone.
5. A caller of `send_message` handles `SendResult::NoSuchType`. A client that tells `no-such-instance` from
   `no-such-type` gets the second for a send to an actor whose type is not registered; both are a `404`.
6. A node that retried its store at start stops on a migration that violates a constraint; read the reason, fix the
   data and start it again.
7. A ref whose `Serialize` writes a unit while its `Deserialize` reads a string has no address any more; make the two
   agree.

### Changed (breaking)

- `Actor::Message` is removed: the message type is declared once, on the ref (`ActorRef::Message`). A handler takes
  `<Self::Ref as ActorRef>::Message`, and so do `Turn::send_self` and `send_self_with`.
- `Unhandled` and `Actor::UNHANDLED` are removed, from the crate root and the prelude too. A message that cannot be
  decoded (a type name the family does not have, or a payload that does not fit) ends `failed` with the reason, without
  a retry, and no handler runs: what `Unhandled::Fail` did. `TurnInfo::unhandled()` stays and still gives a plugin the
  reason.
- Functions that returned a text as their error return a named error type of their module. It holds the text, prints
  it as before and implements `std::error::Error`, so `?` carries it into `anyhow` or an error of the host:
  `RetryError` (`RetryPolicy::new`, `Backoff::exponential`, `Backoff::fixed`), `RetentionError` (`Keep::keep_for`,
  `Keep::last`), `IdError` (`MessageId::new`, `NodeId::new` and their `TryFrom<String>`), `MessageError`
  (`message::encode`, `message::decode`, `FamilyInfo::of`, `schema::message_schemas`), `ContractError`
  (`Contract::from_json`, `Contract::of`), `DefinitionError` (`actor::contract_of`; it gives its reasons with
  `reasons()` and prints them joined with "; ") and `RequestError` (`BulkRequest::selection`,
  `SendRequest::delivery`).
- `runtime::limits::check`, `check_envelope` and `check_json` are no longer public; nothing outside the core called
  them. The limits themselves, the constants of that module, stay public.
- `StartError.problems` is a list of `StartProblem` (exported next to `StartError`), an enum open to new cases with
  two: `ContractConflict { actor, type_name, registered_hash, node_hash, reason }` and `Other(sentence)` for a setting
  out of range, a plugin installed twice, a malformed definition (one problem per reason), a type hosted twice, a store
  failure while registering and a node that is not new. `StartError` can still be cloned and prints what it printed
  before. `store::hash_conflict_reason` is no longer public.
- A send to an actor whose type is not registered answers `SendResult::NoSuchType`, over HTTP `404 no-such-type`, as
  a create of such an actor does; before it answered `404 no-such-instance`, "… does not exist", although the actor
  may exist. `no-such-instance` stays for a registered type that has no such actor. The check for a known id still
  runs first, so a repeated send answers as a duplicate while its message is pending or its outcome is still shown. A
  retry of a failed message is no send: it is accepted whether or not the type is registered, and waits in the mailbox.

### Fixed

- The detail of a `422 invalid-payload` says its reason once: `Payload of 'Add' cannot be decoded: …`, no longer
  `Payload of 'Add' cannot be decoded: Payload of 'Add' cannot be decoded: …`. For a payload that is not a JSON object
  it is `Payload of 'Add' must be a JSON object`, no longer with `Payload of 'Add' cannot be decoded: ` in front.
- A statement of a migration that violates a constraint of the database (SQLite `SQLITE_CONSTRAINT`, PostgreSQL
  SQLSTATE class `23`), such as two keys that become one name in migration 3, fails the open with
  `StoreError::Invalid`, which names the schema version it could not reach and holds the database's message; the
  database stays at its version. Before it was `StoreError::Unavailable`, which tells a node to try again. A lost
  connection, a locked database, a deadlock and a missing privilege stay `Unavailable`.
- A ref whose `Serialize` writes a unit while its `Deserialize` reads a string (a `Serialize` written by hand, `into` a
  unit type with `try_from = "String"`, `serialize_with` on a newtype) has no address: a send to it or a create of it
  fails at the call (`TurnError::Invalid`). Before it got the address of a singleton, `type/_`, for every value.

### Unchanged

- The text errors of `cicada-extras` (`CrashLoopGuard::new`, `DeadLettersActor::with_capacity`) and of `cicada-test`
  (`check_contracts`, `check_state_decodes`) stay as they are, and so do `AddressError`, `TimeError` and the text in
  `TurnError::Invalid`.

## 0.6.0 — 2026-11-11

A breaking release: a key is one name (ADR 0018, its third step; ADR 0021). A ref is written as one string, or is a
unit struct for a singleton; a `:` is an ordinary character of a name; contracts and the views of actors and types
hold no key fields. Every contract hash changes, and the store schema goes to version 3 with a migration that is not
additive. Nodes of 0.5.x and 0.6.0 must not share a database.

### Upgrading

1. A ref with two or more fields gets one string and joins its parts itself, with a separator its parts cannot hold. To
   keep reaching the actors that exist, join with `:` in the old order of the fields: the address `account/acme:7` of
   the old ref `{tenant: "acme", id: 7}` is the address of the name `acme:7`. A field that is not a string (a number, a
   boolean, a character, an enum variant) becomes one. A ref can also keep its typed fields and name `String` as its
   serde form (`#[serde(into = "String", try_from = "String")]`; README, Define an actor type). Such a ref is written
   differently inside states and messages, where refs travel as JSON (such as `reply_to: Order` in the saga example), so
   a state or a pending message from before no longer decodes and its turn ends `failed`. The plain way is to let its
   actors finish and drain their mailboxes with the old version. Where that is not possible, read the old form where the
   ref is held: `deserialize_with` on the field of the state or the message that holds the ref, not on the ref itself. A
   ref's one field cannot have a serde alias, and a ref cannot use a reader that takes more than one form
   (`deserialize_any`, `from` an untagged enum): the start check counts what the reader declares. A ref that keeps its
   one string field is not touched.
2. In the code, replace `ActorAddress::of(type, values)` with `ActorAddress::of(type, name)`, which takes one name,
   and `key_values()` with `name()`. Drop `to_params`, `from_params`, `RefBinding::key_fields`, the key argument of
   `Contract::new`, `Contract::key_fields`, `Contract::params_of`, `TypeView.key`, `ActorView.params` and
   `ActorSnapshot.params`. Contract snapshot files of an earlier version keep passing: a `key` entry is ignored.
   Then check every ref before the database is migrated: a ref that is not one string stops a node at start, which
   is after its store has migrated the database. Run the tests (a test on `TestActors` hosts the types and runs the
   same check), or start a node on a new database.
3. Upgrade every user of `cicada-client` together with the nodes: a client of 0.5.x cannot decode the view of an actor
   or a type from a node of 0.6.0, because its types require `params` and `key`.
4. With the old version, find the keys of two fields that become one name, such as (`a:b`, `c`) and (`a`, `b:c`),
   which both become `a:b:c`. This query lists them, on SQLite and on PostgreSQL (in the store's schema):

   ```sql
   SELECT replace(address, '%3A', ':') AS address, count(*) AS actors FROM actors
       GROUP BY replace(address, '%3A', ':') HAVING count(*) > 1;
   ```

   Delete one actor of each pair with the old version (`DELETE /actors/{type}/{key}`); an actor cannot be renamed.
   Otherwise the migration fails on the primary key of `actors` with the database's own error, and the database stays
   at version 2. Both stores report it as unavailable (`StoreError::Unavailable`). On SQLite the open fails and the
   node does not start; the sample node exits. On PostgreSQL a node that retries an unavailable store keeps retrying:
   the sample node logs "PostgreSQL unavailable" every second until its start timeout of 60 s. Outcomes are not
   checked: those of two actors deleted before merge under one address.
5. Stop every node of the old version: a node of 0.5.x does not open a database of version 3, and a running one
   refuses the contracts that the new nodes register.
6. Start the new version: the nodes that host a type before the nodes whose turns create actors of it, and nodes that
   only send last. The first node migrates the schema to version 3; each node registers its types. Migration 3
   removes every registration, so until a node that hosts a type starts, that type is not registered: its actors can
   be read and deleted, and messages already in a mailbox wait; a create of one and a send to one from outside a turn
   are refused (over HTTP `404`), and a turn on another node that creates one ends `failed` without a retry, and a
   raw send to one in a turn is refused. A host whose nodes all host the same types has no such window. Where two
   kinds of nodes create actors of each other's types, no order is safe: hold back the messages that start such turns
   until every node is up.

Or start on a new database; then steps 1 to 3 are left. There is no way back: 0.5.x does not open a migrated
database.

A listing prefix that holds the encoded colon itself stops matching, because the stored spelling of a colon is `:`
now: `x%3A` given to `ActorSystem::list_actors` (or another listing) in code, or `%253A` in a URL. Over HTTP a query
value is URL-decoded first, so `?prefix=x%3A` arrives as `x:` and still matches. Write `:`.

### Changed (breaking)

- A ref holds one name. What counts is what serde does with it: a struct of which serde writes one field, whose value is
  a string (a `String`, a newtype around one, a `Uuid`; a field with `#[serde(skip)]` does not count, so such a
  `PhantomData` is fine); a type that serde writes as a string itself (a newtype around a `String`, or one that names
  `String` as its serde form); or a unit struct or a struct that declares no field to serde, a singleton with the key
  `_`, as before. A ref that declares a field and writes none (`skip_serializing`, or `skip_serializing_if` when it
  skips) has no address. Only a string counts: a number, a boolean, a single character and an enum variant are refused,
  although the last two worked as a key field before. A ref's one field cannot have a serde alias, and a ref cannot use
  a reader that takes more than one form (`deserialize_any`, `from` an untagged enum): the start check counts what the
  reader declares. A node that hosts a type whose ref is not one string does not start, and the error names the ref and
  what its `Deserialize` asks for. `ActorRef::address` fails for a ref that serde does not write as one string, so a
  send to it or a create of it fails at the call (`TurnError::Invalid`) and the turn can go on.
- A name may hold any text and must not be empty. In an address it is percent-encoded as before, except that `:` is
  now written as it is: `percent::encode` keeps `A-Z a-z 0-9 . _ ~ -` and `:`. A `:` separates nothing, so an old
  address such as `account/acme:7` stays valid as the one name `acme:7`, and `ActorAddress::parse` reads `a%3Ab` as
  `a:b`. The keys `a:`, `:a` and `a::b` are valid now.
- `ActorAddress::of(type_name, name)` takes one name; the singleton is the name `ActorAddress::SINGLETON_KEY`.
  `ActorAddress::name()` gives the decoded name and replaces `key_values()`.
- `to_params`, `from_params` and the serde bridge behind them (`address/params.rs`) are removed; a small reader takes
  the one string out of a ref and puts it back. `RefBinding` holds no list of fields: `key_fields()` is removed, and
  `RefBinding::new` checks the ref by what its `Deserialize` asks for.
- A contract no longer lists key fields: not in `Contract::new`, not in its JSON form (`type`, `state` and
  `messages`), not in its hash. Every contract hash changes; renaming the one field of a ref keeps the hash.
  `Contract::key_fields` and `Contract::params_of` are removed. `Contract::from_json` ignores a `key` entry, so a
  contract of an earlier version reads as the same contract.
- `TypeView.key` (`GET /types`, `GET /types/{name}`), `ActorView.params` (`GET /actors/{type}/{key}`) and
  `ActorSnapshot.params` leave the wire format and the API; `docs/openapi.json` follows. The command line loses the
  `KEY` column of `cicada get types`, and the terminal UI the `Key` facts of an actor and a type.
- A node that hosts a type no longer refuses an address because it is not the spelling its ref writes (`x/007` for an
  integer): there is one spelling per name. It still decodes the address as its ref and refuses one the ref does not
  accept (`422 invalid-address`): a singleton accepts only `_`, and a ref with a reader of its own may refuse a name.
  A typed send to a turn's own ref goes to the address that ref writes, no longer always to the claimed address.
- Schema version 3 (both stores): migration 3 removes every registration and rewrites `%3A` to `:` in
  `actors.address`, `messages.actor_address` and `outcomes.actor_address`, only in rows that hold `%3A`. The sender
  of a message and the addresses inside a stored envelope are read through `ActorAddress::parse`, which gives the new
  spelling. It is not additive (see Upgrading).

## 0.5.1 — 2026-11-11

No change to the wire format or the store schema: nodes of 0.5.0 and 0.5.1 can share a database.

### Fixed

- A store on PostgreSQL opens over TLS. The feature `postgres` builds the driver with TLS: rustls on the crypto
  provider `aws-lc-rs`, the one of `cicada-client`, trusting the built-in list of public CAs. A URL with
  `sslmode=require`, `verify-ca` or `verify-full` no longer fails with "SQLx was built without TLS support enabled";
  `sslrootcert` names the file of a private or cloud-provider CA, and `sslcert` and `sslkey` those of a client
  certificate. Without `sslmode` in the URL the driver takes `PGSSLMODE`, and without that the default `prefer`,
  which now means TLS without checking the server's certificate when the server offers TLS, and plain text when it
  does not; once the server has offered TLS, a failed handshake fails the connection, and `sslmode=disable` is the
  way back to plain text. Set the mode on purpose (docs/operations.md, TLS for PostgreSQL). A host that adds a
  library that builds rustls on `ring` must install a default crypto provider at start. A host with the feature
  `postgres` now compiles a C library (`aws-lc-sys`), so its build needs a C compiler. The feature `sqlite` builds no
  TLS.

## 0.5.0 — 2026-11-11

A breaking release: the store trait leaves the public API (ADR 0018, its second step). A host opens one public type,
`Store`, and the two SQL stores move into `cicada`, each behind a cargo feature. Nothing changes in the database: no
migration, and nodes of 0.4.0 and 0.5.0 can share one.

### Upgrading

1. `Cargo.toml`: drop `cicada-store-sqlite` or `cicada-store-postgres`, and name the feature on `cicada`:
   `cicada = { git = "…", tag = "v0.5.0", features = ["sqlite"] }` (or `["postgres"]`, or both). `cicada-test` stays a
   dev-dependency.
2. Open the store with `Store::sqlite(path, options)` or `Store::postgres(url, options)` (`cicada::Store`), and pass it
   to `ActorSystem::builder`. Replace `Arc<dyn Store>` with `Store`, and `PostgresStoreConfig` with `PostgresOptions`
   (`cicada::store::PostgresOptions`; `SqliteOptions` is `cicada::store::SqliteOptions`).
3. Replace calls on the store with calls on the system: `store.now()` with `system.now()`, `store.next_due_at(&types)`
   with `system.next_due_at()` (it takes no types: it answers for the types the node hosts, and `None` when it hosts
   none), and `store.running_turn(…)` and `store.pending(…)` with the methods of the same name. What differs: every
   call on the system returns `OpError`, not `StoreError` (a store failure is `OpError::Store`), and `system.pending`
   answers an `Option` of a page, `None` when the actor does not exist, where the store answered an empty page.
   `system.now()`, `system.next_due_at()` and `system.running_turn(…)` answer the same values as the store did.
   `hash_conflict_reason` is now `cicada::store::hash_conflict_reason`.
4. Replace `system.store().close()` with `store.close()` on the store the host opened.
5. In tests: `TestActors` is unchanged. Replace `InMemoryStore::default()`, `with_clock(…)` and `new(…)` with
   `Store::memory()`, `Store::memory_on(…)` and `Store::memory_with(…)`; read a state with `system.get_actor(…)`
   instead of `store.get(…)`; replace a `store.claim_due(…)` that plays a crashed node with `claim_and_abandon`.

### Changed (breaking)

- The `Store` trait is private to `cicada` (named `Backend` inside it), and so are the types only a backend needs:
  `CommitRequest`, `CommitResult`, `Claim`, `ActorCreate`, `StateChange`, `OutgoingMessage`, `NodeRecord`, the results
  of store-only calls (`CreateResult`, `EnqueueResult`, `RegisterResult`, `RenewResult`), the schema modules of the
  stores (`schema::VERSION`), `is_listening` and `cicada::store::support`. The compiler enforces it: code outside the
  core can neither implement a store nor call one.
- `Store` (`cicada::Store`, also `cicada::store::Store`) is a public type that a host cannot look into: it holds one
  backend and is cheap to clone, and its clones share the backend. `Store::sqlite(path, options)` (feature `sqlite`)
  and `Store::postgres(url, options)` (feature `postgres`) open one; `close()` releases it for every clone.
  `ActorSystem::builder` takes a `Store`.
- `ActorSystem::store()` is removed. The host closes the store it opened; after `close` every operation fails as
  unavailable and HTTP answers `503 store-unavailable`.
- The SQLite and PostgreSQL stores live in `cicada`, behind the features `sqlite` and `postgres`. No feature is on by
  default: without one the crate builds and opens no store. The crates `cicada-store-sqlite` and
  `cicada-store-postgres` are removed, and with them the names `SqliteStore` and `PostgresStore`.
- PostgreSQL is opened from a URL only: `connect_with` and the re-exported sqlx types (`PgConnectOptions`,
  `PgSslMode`) are removed, so no type of the SQL driver is in the public API. `PostgresStoreConfig` is renamed
  `PostgresOptions` and keeps its fields.
- The in-memory store, the test clocks and `TestActors` live in `cicada::testing`, behind the feature `testing`, which
  `cicada-test` turns on. `cicada-test` exports them under the names they had, so a test on `TestActors` changes no
  import. The name `InMemoryStore` is removed: `Store::memory()`, `Store::memory_on(clock)` and
  `Store::memory_with(clock, retention)` open the in-memory store. `TestActors::store()` returns the `Store`.
- The crates `cicada-store-conformance` and `cicada-fuzz` are removed. The conformance suite, the randomised tests and
  the runtime tests that need the store trait are test code of `cicada`: `cargo test -p cicada` runs the conformance
  cases for the in-memory store and SQLite, and for PostgreSQL when `CICADA_PG_URL` is set. A long randomised run is
  `PROPTEST_CASES=100000 cargo test -p cicada --lib tests::fuzz`.

### Added

- `ActorSystem::now()`, the store's time, and `ActorSystem::next_due_at()`, the earliest time at which a message of a
  type the node hosts may become claimable (paused actors left out).
- `claim_and_abandon(store, types, lease, limit)` (`cicada::testing`, exported by `cicada-test`) plays a node that claims
  a turn and dies: it claims what is due as a node of its own, commits nothing and returns an `AbandonedClaim` per
  claim, so the message is claimed again when the lease runs out.
- `cicada::store::hash_conflict_reason`, the one function of the old `store::support` that stays public.
- A conformance case pins that every operation of a closed store fails as unavailable, on every backend.

## 0.4.0 — 2026-11-11

A breaking release: every actor has state (ADR 0018, its first step). The store schema goes to version 2 with a
migration that is not additive, and the contract of every type that was stateless gets a new hash. Nodes of 0.3.x and
0.4.0 must not share a database.

### Upgrading

1. In the code, replace `Stateless` with `NoState` and `create_stateless(&r)` with `create(&r, &NoState {})` (on
   `Turn`, `ActorSystem`, `ActorClient` and `TestActors`), and give every create over HTTP a `state`:
   `{"state": {}}` for a `NoState` type, `cicada create actor ADDR --state '{}'` on the command line.
2. Delete the contract snapshot files of the formerly stateless types; the next test run writes them again. A snapshot
   with `"state": null` is no longer a contract, so `assert_contracts_match` fails on it, also with
   `CICADA_UPDATE_CONTRACTS=true`.
3. A type whose state encodes to `null` (`()`, a unit struct, a top-level `Option`) cannot be upgraded in place:
   change its state to a struct and, with the old version, reset the type (delete its actors, then
   `DELETE /types/{name}`), as for any contract change.
4. Stop every node of the old version: an old node that writes an actor without a state fails on the new schema.
5. Start the new version, the nodes that host the formerly stateless types first. The first node migrates the schema
   to version 2, and each node registers its types. Until a node that hosts a formerly stateless type starts, that
   type is not registered: its actors can be read and deleted, and messages already in a mailbox wait; a create of
   one and a send to one from outside a turn are refused (over HTTP `404`), and a turn on another node that creates
   one ends `failed` without a retry.

Or start on a new database; then steps 1, 2 and 4 are left, and of step 3 only the change of the state to a struct
(no reset). There is no way back: 0.3.x does not open a migrated database.

### Changed (breaking)

- `Stateless`, the `ActorState` trait and `create_stateless` (on `Turn`, `ActorSystem`, `ActorClient` and
  `TestActors`) are removed. `Actor::State` is any `Serialize + DeserializeOwned + JsonSchema + Send + Sync` type.
- `NoState` (`cicada::NoState`, also in the prelude) is the state of a type that keeps no data: an empty struct, stored
  as `{}`. It refuses unknown fields, so a node that hosts the type refuses a state such as `{"oops": 1}`.
- State is never absent. In the store the column is `NOT NULL`; `Claim.state`, `ActorRecord.state`,
  `ActorCreate.state` and `StateChange::NewState` hold a `Value`, and `Store::create` takes one. A contract always has
  a state schema: `Contract::new` and `Contract::state_schema` use a `Value`, and `Contract::from_json` refuses a
  contract whose `state` is absent or `null`. On the wire `ActorView.state`, `TypeView.state` and
  `CreateActorRequest.state` are a `Value` and always written; `ActorSnapshot.state` is a `Value` too, and
  `CreateActorRequest` no longer implements `Default`.
- Schema version 2 (both stores): migration 2 gives every actor without a state, or with the state `null`, the state
  `{}`, makes the column `NOT NULL` and removes the registration of every type without a state schema, so that a node
  that hosts such a type registers it again at start. It is not additive (see Upgrading).
- `PUT /actors/{type}/{key}` needs a state: an empty body or a body without `state` is a `400`.
  `ActorSystem::create_actor` and `ActorClient::create_actor` take a `Value`. `cicada create actor` needs `--state`.
- A state that is JSON `null` is refused everywhere: `Turn::create` returns `TurnError::Invalid`,
  `ActorSystem::create_actor` returns `CreateActorResult::InvalidState` on every node (`422 invalid-state` over HTTP),
  and a turn that ends with a `null` state ends its message `failed`, without a retry, and keeps the stored state.
- The contract hash of every type that was stateless changes, because its contract gains a state schema.
- A turn of a `NoState` type that takes `state_mut()` or calls `set_state` writes the state and increases the version,
  as for any other type.
- The command line's types table drops the column that said whether a type has state, and the terminal UI drops the
  "Stateful" fact of a type. `describe_changes` (`cicada-test`) reports any change of the state schema as "state
  schema changed".

## 0.3.2 — 2026-11-11

No library crate changed, only the test crate `cicada-fuzz`: nodes of 0.3.1 and 0.3.2 can share a database.

### Fixed

- The backend comparison of `cicada-fuzz` no longer depends on the order in which a store hands out epochs to
  different instances. When two instances are due at the same instant, `InMemoryStore` and `SqliteStore` may give
  out their epochs in another order (S4 promises an order per address only), and a stale or future epoch
  (`epoch_delta`) then reached different claims in the two. It now moves by rank among the epochs handed to the same
  address. The list that failed a CI run of 0.3.1 is now a test of its own.

## 0.3.1 — 2026-11-11

No change to the wire format or the store schema: nodes of 0.3.0 and 0.3.1 can share a database.

### Fixed

- A duration whose parts sum out of range is a parse error, also over HTTP (the `delay` of a send, a retry or
  retention policy). Before, a debug build panicked and a release build let the sum wrap, so a crafted duration could
  be accepted as a small one.

### Added

- `cicada-fuzz`, a test-only crate of randomised tests: the parsers, a comparison of the store backends, and a node
  simulation under injected store faults. A short run is part of `cargo test --workspace`;
  `PROPTEST_CASES=100000 cargo test -p cicada-fuzz` is a long one. For repeatable runs, the three `tokio::select!`
  calls of the runtime are now `biased`.

- `cicada-cli`, the binary `cicada`: a command line and terminal UI for any node that serves `actor_api()`
  (`actor_api_read()` for the commands that only read). It talks to the node only over HTTP, through `cicada-client`.
  - kubectl-style commands, verb first: `get`, `describe`, `create`, `delete`, `send`, `cancel`, `retry`,
    `deliver-now`, `pause`, `resume`, `purge`, `stats`, `health`. Output as a table, `-o wide`, `-o json` or
    `-o yaml`; `--all` follows the cursor to the last page. A missing item or an error response is exit code 1.
  - Named contexts in `~/.config/cicada/config.toml` (or `$XDG_CONFIG_HOME`, or `$CICADA_CONFIG`), each with a server,
    an optional bearer token and headers; `cicada config get-contexts`, `current-context`, `use-context` and
    `set-context`. `--server`, `--token` and `--context` win over `CICADA_SERVER`, `CICADA_TOKEN` and
    `CICADA_CONTEXT`, which win over the file. On Unix the file has mode 0600 after every write.
  - `cicada tui`: a k9s-style terminal UI. Actors, pending messages, outcomes, running turns, nodes and types,
    refreshed every 2 s; overviews of an actor, message, node or type; a live filter, sorting and the mouse; and
    delete, cancel, retry, deliver-now, pause, resume, purge and stop-turn behind a confirmation.

## 0.3.0 — 2026-11-09

A breaking release (ADR 0017). Every contract hash changes, so nodes of 0.2.0 and 0.3.0 must not share a database: a
0.3.0 node refuses to start on a store where a 0.2.0 node registered its types.

### Changed

- A contract hash leaves out the `description` keywords of the state and message schemas, at any depth. A reworded doc
  comment no longer changes the hash or stops nodes from starting. A property, definition or message type named
  `description` still counts. The published contract (`Contract::to_json`, `GET /types`) keeps its descriptions;
  after a doc comment change it keeps those of the first registration.
- `SqliteStore::open` refuses a database that has no schema version but holds tables, with `StoreError::Invalid` naming
  the path, and leaves the file as it was. A new or empty file is still set up. WAL mode is now set after the
  migration.

## 0.2.0 — 2026-11-09

A breaking release that makes the library smaller (ADR 0011, ADR 0012, ADR 0013) and adds management endpoints (ADR 0014). Nodes of 0.1.0 and 0.2.0 must not share a
database.

### Added

- `actor_api_read`: only the routes that read. Both routers serve `GET /openapi.json`, an OpenAPI 3.1 document, with a
  copy in `docs/openapi.json`. `GET /types/{name}` and `ActorClient::get_type`.
- `ClaimContext::send_headers`: a plugin's `on_claim` can add headers to every message the turn sends; `ActorTelemetry`
  uses it, so trace context reaches the messages a turn sends without code in the handler.

- Management reads and writes over HTTP (ADR 0014): `GET /outcomes?status=&prefix=&since=` (finished messages of any
  status), `GET /stats?prefix=` (`StatsView`: actors, pending messages, oldest due), `GET /messages/{id}/caused` (what
  a message caused, one level down) and `DELETE /types/{name}` (problem type `type-in-use`). In code:
  `Store::outcomes`, `Store::stats`, `Store::caused_by`, `Store::remove_type` (`StoreStats`, `RemoveTypeResult`),
  and `ActorSystem` and `ActorClient` methods of the same names. The schema keeps `caused_by` in a column of
  `outcomes` and indexes it, with `messages.caused_by`.

- Operator actions (ADR 0015). Nodes: `nodes` table written by a 10 s heartbeat of every node, `GET /nodes`,
  `GET /nodes/{node}` (problem type `no-such-node`); `Store::heartbeat_node`, `list_nodes`, `remove_node`;
  `ActorSystem::nodes` and `node`. Running turns: `GET /turns`, `GET /actors/{type}/{key}/turn` (problem type
  `no-running-turn`) and `POST /actors/{type}/{key}/turn/cancel`: the owning node stops the turn at its next heartbeat
  and commits the new `TurnOutcome::Cancelled` (`Store::running_turns`, `running_turn`, `request_cancel`,
  `RenewResult::CancelRequested`, `actors.cancel_epoch`). Mailboxes: `GET /actors/{type}/{key}/mailbox`, with
  `state` per message; `POST .../mailbox/pause`, `/resume` and `/purge` (`Store::set_paused`, `purge`,
  `actors.paused`, `ActorView::paused`). Messages: `POST /messages/{id}/retry` (problem type `message-not-retryable`),
  `POST /messages/{id}/deliver-now` (`Store::deliver_now`), `POST /messages/bulk-cancel` and `/bulk-retry`. Schema
  version 1 gets the table, columns and the partial indexes `actors_due` (now also without paused actors) and
  `actors_running`.

### Changed

- `Store::create` answers `CreateResult::NoSuchType` when the type is not registered, and a commit whose creates name
  an unregistered type is `CommitResult::Rejected`: the store refuses atomically. `ActorSystem::create_actor` no longer
  looks the type up again after the insert. Store implementations and fixtures must register a type before creating an
  instance of it.
- `POST /messages/{id}/cancel` replaces `DELETE /messages/{id}` (same semantics); `GET /actors/{type}/{key}/mailbox`
  replaces `GET /actors/{type}/{key}/messages`; `POST .../messages` stays as send. `ActorClient::pending` is now
  `ActorClient::mailbox`.

### Removed

- `GET /failures`, `Store::failures`, `ActorSystem::failures` and `ActorClient::failures`: use `outcomes` with
  `OutcomeStatus::Failed`.
- The crates `cicada-ui` (the console) and `cicada-docker` (container handles). Their last version is commit `7d43cf0`.
- `Unhandled::Custom`, `Actor::on_unhandled` and `UnhandledDecision`. Use `Unhandled::Fail` or `Unhandled::Drop`.
- Plugins: the `before_commit` hook, `HookSend` and sends from hooks, `HandlerErrorContext::set_outcome`, `outcome`
  and `failure_reason`, reserved `cicada-` headers (`SendResult::InvalidHeaders`, problem type `invalid-headers`), and
  plugins on one type (`ActorType::install`). `Attributes::remove`, `with_mut` and `contains`.
- `ActorSystemBuilder`: `install_shared` and the setters `node_id`, `lease_ttl`, `heartbeat_interval`,
  `poll_interval`, `default_max_turn`, `concurrency`, `shutdown_grace_period`, `shutdown_cancel_timeout` and
  `sweep_interval`. `ActorType::max_turn` and `ActorType::install_shared`.
- Message chains: `GET /messages/{id}/chain`, `ActorSystem::chain`, `ActorClient::chain`, `MessageChain`,
  `MessageChainView`, `ChainNodeView`. `causedBy` stays on every message.
- `GET /types?uri=`, `ActorSystem::type_of`, `ActorClient::type_of`, `TypeMatchView`, `ResolvedActorType`.
- `Store`: `retention()`, `type_def()`, `outcome()`, `resolve()`, `chain_entries()`, `chain_children()`; `ChainEntry`;
  `Page::map`.
- `UriTemplate`, overlap checks between types, `support::resolve`, `ResolvedType`, `ActorAddress::to_http_path` and
  `from_http_path`, `ActorSystem::hosted_templates` (now `hosted_types`).
- `PostgresConnection` and `PostgresStore::connect_as`. Store settings: `transaction_retries`, `connection_timeout`,
  `channel`, `min_idle`, `listener_reconnect_delay` (PostgreSQL) and `readers` (SQLite).
- `cicada-extras`: `Timer`, `ActorOperations`, `Failure`, `Sent`, `OperationError` and the `client` feature.
- `api::Params`, `From<MessageView> for Message`, `ActorSystem::wake_up`, `ActorTelemetry::current_trace_headers`
  (the free function `cicada_otel::current_trace_headers` stays), `cicada_otel::trace_headers` (now automatic),
  `time::SignedNanos`, `time::serde_signed_duration`.
- `sample-service`: `/console/`, `CONTAINERS`, `DATABASE_USER` and `DATABASE_PASSWORD`.

### Changed

- Actors are addressed by type name and key instead of URIs (ADR 0013): `ActorRef` has `const TYPE: &'static str = "sync"`
  instead of `const TEMPLATE`, and the address is `sync/acme`. Several ref fields form the key `b1:7`; a ref without
  fields is the singleton `pricing/_`. `TypeName` replaces `UriTemplate`.
- HTTP paths are `/actors/{type}/{key}` and `/actors/{type}/{key}/messages`. `ActorView` has `address` and `type`, and
  `TypeView` has `name` and `key`. `prefix` is a prefix of the address, without a scheme.
- `Store::create` has no template argument; `ActorRecord`, `Claim` and `ActorCreate` have no template field, and
  `TypeDef.template` is `TypeDef.name`. Every contract hash changes.
- Plugin hooks take a shared context: `on_claim(&self, &ClaimContext)`, `on_handler_error(&self,
  &HandlerErrorContext)`. An `Arc` of a plugin is a plugin.
- Node settings: `ActorSystem::builder(store).config(NodeConfig { lease_ttl, ..NodeConfig::default() })`.
- Durations on the wire are ISO-8601 strings only (`"PT5S"`); `"5s"` and numbers of milliseconds are refused, and so
  is a negative duration. `time::parse_duration` returns a `Duration`.
- Retry and retention policies are decoded strictly everywhere; error texts changed.
- `ActorView::params` is a `BTreeMap`; its JSON keys are in alphabetical order.
- Length limits count characters; canonical JSON sorts keys by bytes.
- `FailureWatcher` reads `outcomes` with the status `failed`.
- `FailureWatcher::new` takes an `ActorSystem`. Dead-letter message ids are `dead-letter-<sha256>`.
- Error texts name hooks as `on_claim`, `on_handler_error`, `on_outcome`.
- The HTTP API has twelve endpoints.

### How to move

- A timer: keep the id that `turn.send_self_with(..)` returns in state and cancel it with `turn.cancel(&id)`
  (README, Extras).
- A plugin that sent messages or changed an outcome: do it in the handler.
- PostgreSQL credentials: put them in the URL, or build `PgConnectOptions` and call `connect_with`.

## 0.1.0

The first version: the port of the Kotlin library (ADR 0001 to 0009).

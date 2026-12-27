# End-to-end and fault tests

The sample service (`sample-service`) in Docker, driven over HTTP only:

- `docker-compose.yml` — compose project `cicada-rs-e2e`: PostgreSQL 18 (host port 25432), `node-1`..`node-3` hosting
  every type (9081–9083) and a send-only node (9084, `CICADA_TYPES=none`), all from the image `cicada-rs-sample:e2e`,
  whose entry point runs `serve`. `CICADA_LEASE_TTL=5s`, `CICADA_POLL_INTERVAL=200ms`,
  `CICADA_SHUTDOWN_GRACE_PERIOD=5s`. The nodes run with `CICADA_NO_AUTH`, which defaults to `true`; to run the stack
  with `API_TOKEN`, set it and `CICADA_NO_AUTH=false`.
- `tests/suite/` — the automated suite (fault tests and E2E) against that stack, plus single SQLite nodes started with
  `docker run` (9090, `sqlite-1` with `CICADA_NO_AUTH=true`, and 9091, `auth-1` with `API_TOKEN`). One module per test
  class; `src/` is the harness (docker CLI, nodes, polling, ordering checks, the suite runner).
- `SampleExecutorTest` runs ninth, after the SQLite class: a send-only server (`--types none`, host port 9095) and
  `cicada-sample-executor worker --server` from the same image, on their own network `cicada-rs-e2e-executor`. The
  server takes one worker and one operator hash from `SAMPLE_TOKENS`; no file is written or mounted. The executor uses
  the worker token in `CICADA_TOKEN` and hosts `e2e.counter`, `e2e.slow`, `e2e.flow` and `cicada.dead-letters`, so
  registration lists four types; the harness uses the operator token. The executor has no HTTP health check or database
  mount; it gets an unreachable `CICADA_STORE` and `--node-id exec-worker` overriding its environment id. The class
  checks selected-type registration, no sample singleton or watch, a counter recording `exec-worker`, the worker rows in
  `GET /workers` and `exec-server` alone in `GET /nodes`, and exit code 0 after SIGTERM. A token step checks that the
  worker token creates (201), sends (202), creates `cicada.dead-letters/_` and sets the `*` watch, and gets 403 on
  `DELETE /actors/…` and `GET /actors`; that no token is 401 and `/ready` 200; and that the operator token reads and
  deletes. A flow step creates a run of the test flow `e2e.flow` with a child run and sends it `Continue`: as only the
  executor hosts the type, every flow turn runs in the worker over HTTP. The parent ends `done` with output 2 and the
  child with 1 (the child's outcome reached the parent as its reply), each counter holds one step recorded under
  `exec-worker`, and the parent took at least two durable sleeps of 2 s. A third container, `cicada-rs-e2e-boot-worker`,
  runs the original `cicada-sample-service worker --server` with the worker token, `--types
  e2e.counter,cicada.dead-letters` and `--node-id boot-worker`: its start hook creates `e2e.counter/started-boot-worker`
  with exactly one step, and SIGTERM exits 0. `target/e2e-logs/executor-<time>.log` holds the logs of both workers.
  Teardown removes the three containers, their anonymous volumes and the network, also after a failure.
- `ContainerDockerTest` runs tenth: `DockerRuntime` of `cicada-containers` against the daemon `connect()` finds, as
  the `docker` CLI does, so no `DOCKER_HOST` is needed. It uses `postgres:18`, pulls `busybox:1.37.0` (removed first when no container uses it) and runs a
  `registry:2` with basic auth for the private pull, so it needs registry access. One test builds the image
  `cicada-rs-e2e-ctr-bash-sh`, `postgres:18` with bash as its `/bin/sh`, and removes it; another puts a Unix socket of
  its own before Docker's, so `DOCKER_HOST` or the context must name a Unix socket. One closes the connection during
  starts, as a killed node does, until Docker gives one up. Two host the ready-made container job on a SQLite file: one
  stops, removes and cancels a job while its registry is paused in the middle of the pull, one loses its node between
  the create and the start, with and without a stop before the next node comes. Both read Docker's events to see what
  was started. Everything it makes is named
  `cicada-rs-e2e-ctr-*` and labelled `cicada-rs-e2e=containers`; its hooks sweep that label and the suite's teardown
  removes it. Run only this class with `CICADA_E2E_ONLY=ContainerDockerTest` (the stack still comes up first).
- `ObjectStoreDockerTest` runs eleventh: `ObjectOutputStore` of `cicada-containers` (features `objects-aws` and
  `objects-azure`) against RustFS, `rustfs/rustfs:1.0.4`, and Azurite, `mcr.microsoft.com/azure-storage/azurite:3.38.0`,
  each run by tag and digest, so it needs Docker Hub and MCR. RustFS replaced MinIO in 0.33.3: MinIO's repository is
  archived and publishes no images, and the Bitnami legacy builds get no updates and may be removed. Its containers
  `cicada-rs-e2e-obj-rustfs` and `cicada-rs-e2e-obj-azurite` publish 9000 and 10000 on local ports Docker picks (read
  with `docker port`) and carry `cicada-rs-e2e=containers`; its hooks remove them and the suite's teardown removes the
  label. The class makes up its credentials for each run: a RustFS access key and secret, whose bucket it creates with
  a `PUT` signed by object_store's `signed_url`, and an Azurite account and key in `AZURITE_ACCOUNTS` (no well-known
  key), whose blob container it creates with one Shared Key signed request.
  On each backend: `check_output_store` under two prefixes; eight stores, each with its own client, appending after one
  cursor (one `Ok`, seven `Conflict`, every line once); `check_create_only`, leaving nothing under `probes/`; `remove`,
  then a fresh container; a wrong secret gives `Other`; a file whose header is over 4 KiB is listed, so the backend
  honours `If-Match` on a ranged read. About 20 s on top of the stack. Run only this class with
  `CICADA_E2E_ONLY=ObjectStoreDockerTest`.
- `AgentRunDockerTest` runs twelfth: `AgentRun` of `cicada-agents` with `DockerRuntime`, in the test process, on a node
  on a SQLite file with a `FolderOutputStore` and a folder of secrets in a temporary folder, on real time. The suite
  builds the `command`, `claude-code` and `door` targets of `images/agent/Dockerfile` as `cicada-rs-e2e-agent:command`,
  `cicada-rs-e2e-agent:claude-code` and `cicada-rs-e2e-agent:door`, then `e2e/images/fake-claude` on the `claude-code`
  one as `cicada-rs-e2e-agent:fake-claude`, right after the sample image, outside the 4-minute bound of a test, so it
  needs Docker Hub and npm, and the first build compiles `cicada-sandbox` in Docker. The class's catalog names them by
  their targets, and `fake-claude`, with `"pull": "never"`. Its tests: a command run whose result reports `id -u`,
  `/proc/1/cmdline` and the owners of `/work` and `/out` answers `completed` with uid 10001, process 1
  `/usr/local/bin/cicada-sandbox run` and both folders owned by 10001; a run whose result the schema refuses answers
  `invalidOutput`; a `sleep 300` run cancelled once its container runs ends cancelled; and `claude --version` on the
  `claude-code` image answers `completed`, its transcript showing `2.1.346 (Claude Code)`; a run that writes `one`, then
  `two` 4 seconds later, has its transcript read on its node through `AgentRuns::transcript`: `one` comes while the run
  runs, then every event to `ended` in `seq` order, and a read after the end gives the same events from
  `/out/transcript.jsonl`; and a run whose container, while it runs, is on its run's network `<container>-net` as
  `agent` and on no other, the network internal, isolated and labelled `cicada.agent-run` with the run's address, and
  whose TCP connect to `1.1.1.1:443` fails; and a Claude Code run of the fake `claude`, whose door, while the fake
  waits, is on the run's network as `door` and on the egress network `cicada-rs-e2e-egress`, which the test makes with
  the suite's label, and does not answer on its address there, and whose outputs hold the door's `204` to the fake's
  `door:8080/ready`; the fake's image sets `ANTHROPIC_API_KEY=image-key`, yet the fake gets the door's URL and the
  run token, and the door answers it `404` on `GET /v1/models` with that token and `401` with another, while no part
  of the test's key is in the agent container's environment, Claude Code's or `/in/run.json`; and a Claude Code run
  of the fake whose catalog profile lists two names of a server on the egress network, `private-ok.e2e.test` with
  `private` and `public-only.e2e.test` without, both on port 8080: the fake asks for both and `unlisted.e2e.test`
  with `curl -p` through the proxy the runner gives it, the first passes, the second is refused `egressPrivate`, the
  third `egressHost`, and the run's end counts one tunnel and the two refused names. The server,
  `cicada-rs-e2e-egress-target`, carries the suite's label; and a `command` run of `sh` in the fake's image whose
  profile lists `private-ok.e2e.test` alone, under a catalog with a door section and no LLM section, which gets a door
  without the LLM: its `secret` step saves the run token
  only, its program has the proxy variables at the door with that token and no LLM variable, its `curl -p` reaches the
  listed name and is refused `unlisted.e2e.test`, and the end counts one tunnel, the refused name and an `llm` without
  requests or cost, and names the door's outputs, while no part of the test's key is in the program's environment; and
  a `command` run with that profile whose node is lost between the start of the door and the write of its files: the
  node runs on a tokio runtime of its own, its `ContainerRuntime` starts the door through a `docker start -a -i` that it
  kills without writing, and the runtime is then shut down; a second node on the same store takes the run over after the
  lease of 30 s, makes the door again, and the run completes, its program run once; and
  a Claude Code run that asks for the tool `search` of the catalog's MCP server `remote`, at a `.invalid` host, whose
  door gets the server's secret trimmed as
  `/in/mcp-remote.key` and whose Claude Code MCP config holds the server `door` with the run token: the fake's
  `tools/list` is empty, as the server cannot be reached, a call of `remote__search` is a tool error naming the cause,
  one of `remote__other` is refused (`-32602`), and the end counts the call, its error and the refusal; and a Claude
  Code run of the app's own tools, whose catalog's app section names the route the test process serves with an
  `ActorTools` of a desk actor on its loopback at `http://host.docker.internal:<port>`: the fake lists only `app__echo`
  and `app__lookup`, gets the desk's answer with the run's address from `echo` and its error reply as a tool error from
  `lookup`, `app__other` is refused and never reaches the app, and the end counts both calls under `app/<tool>` with no
  error. That step needs a Docker that gives containers the name `host.docker.internal` for the host (Docker Desktop,
  OrbStack); on one without it, such as Linux's Docker Engine, it fails, as the door cannot reach the route; and a
  command run with changes on the `command` image, and one on `claude-code`, each checking a commit out of a bare
  mirror made with `--ref-format=reftable` whose two branches differ only in case, as Factory makes its mirrors, and
  writing `git rev-parse HEAD` as its result: each completes with the commit as its result and as its changes' base.
  That step needs the host's git 2.45 or later to make the mirror (`git init --ref-format=reftable`); with an older
  git it fails with a message that names that need; and a command run whose `/out/result.json` a second run names as its stored input `prev.json`, which its program reads at
  `/in/prev.json`, mode 644, and copies into its own result. A run whose door the test kills with `docker kill`
  completes with `countsIncomplete`. A last step runs the pinned Claude Code itself, without a network and without a
  key: `e2e/tests/suite/claude_code.mjs`, a command run's program on the `claude-code` image, puts a made-up LLM behind
  the image's own runner and door. It checks which models the subagents ask for and with which betas, that a door
  refuses those that the run did not name, and that `keepThoughts: false` leaves no thought and a session that goes on,
  also after Claude Code compacted it. When a new version of Claude Code asks for other models or betas, this step fails
  and shows them. Each checks that no container and no run network is
  left. Agent containers and doors carry no label, so everything is named
  `cicada-rs-e2e-agent-*`, their networks too: the class's hooks and the suite's teardown remove containers and
  networks by that name. Run only this class with `CICADA_E2E_ONLY=AgentRunDockerTest` (the stack
  still comes up first).
- `StockAgentRunsDockerTest` runs thirteenth: agent runs in the stock server (ADR 0148), from the images above. A node,
  `serve --types none` without the Docker socket, and a runner, `worker --server` with it and with a catalog, share a
  volume for the logs and files. A token that may only call `cicada.agent-run` starts `command` runs that print a line
  each second. The node shows more and more of the log while the run goes on, and the file of the run after its end. A
  TypeScript program, `e2e/typescript/agent-run.ts` run by the host's `node` (version 26 or later on the `PATH`), is the app: it
  follows the transcript of a run while it goes on, through a restart of the node, stops another run, and reads both
  ends and a file. In a third run the test kills the runner and the node, and starts them again: the run goes on in the same container, each
  line is there once, and it has one end. Everything is named `cicada-rs-e2e-agent-stock-*`, and the volumes have the
  suite's label. Run only this class with `CICADA_E2E_ONLY=StockAgentRunsDockerTest` (the stack still comes up first).
- `TypeScriptFlowDockerTest` runs fourteenth: flows across languages and containers. A stock server from the image of
  `images/server/Dockerfile` with its Docker socket and with tokens, under the compose project `cicada-rs-e2e-flows` and
  a host port that Docker picks; a TypeScript worker, `e2e/typescript/worker.ts`, run by the host's `node` (Node 26 or
  later on the `PATH`, no packages needed); and a Rust worker in the test process, both over HTTP. It runs a TypeScript
  flow that runs `busybox:1.37.0` through `step.container` and gets its end; one whose container prints 300 lines and
  leaves a file, both read over HTTP after the container is gone, as the image keeps them in `/data/outputs`; a
  TypeScript parent that awaits a Rust child; a Rust parent that awaits a TypeScript child; and a TypeScript flow whose
  container runs `sleep 300`, which the test cancels while the container works: the run ends cancelled, and no container
  named `cicada-rs-e2e-flows-job-*` is left. It runs the dashboard of `typescript/examples/dashboard`, installed as the
  quickstart below, with a `read` token while a flow runs a container that prints for 20 seconds: the output must hold
  the run, an open failure, the worker and every line to the end of the container, and no character that drives a
  terminal, though the key, the error and the lines hold some. It also runs the quickstart of
  `typescript/examples/quickstart` as its README says: `npm ci` and `npm pack` in a copy of `typescript/` in a temporary
  folder (the checkout gets no `node_modules` or `dist`), `npm install` of that file in a copy of the example in a
  folder of its own, its worker, and `node start.ts`, whose output must hold the greeting of its container; the worker's
  output is in `target/e2e-logs/typescript-quickstart-worker.log`. A last step compiles a worker for Linux, with
  `bun build --compile --target bun-linux-arm64` or `bun-linux-x64` as the Docker machine is (Bun 1.5.0 or later as
  `bun` on the `PATH`, and the network for Bun's target), from `e2e/typescript/bun-worker.ts`. It runs that file in a
  `debian:12-slim` container, `cicada-rs-e2e-flows-bun-worker`, on the compose project's network. The worker's flow
  `bun.pause` does a step, sleeps 12 seconds and does a step. The test kills the container after the first step, waits
  until the sleep is over, and starts the container again: the run ends `done` with the runtime `bun 1.x`, and the
  second step ran in another start of the program (`target/e2e-logs/typescript-bun-worker.log`). The class's hook and the suite's teardown remove the
  project with its volumes and those containers, and the hook stops `node`; the worker's output is in
  `target/e2e-logs/typescript-worker.log`. Run only this class with `CICADA_E2E_ONLY=TypeScriptFlowDockerTest` (the
  stack still comes up first).
- `StockServerDockerTest` runs last: the stock server, `cicada-server`, from the image of `images/server/Dockerfile` and
  with the two compose files next to it as they are, under the compose project `cicada-rs-e2e-server`. The API has the
  host port that Docker picks, and the image the tag `cicada-rs-e2e-server:e2e`, so a `cicada-server` of your own stays.
  It starts on SQLite with the Docker socket, runs `busybox:1.37.0` through `cicada.container` over HTTP and finds no
  container left, follows a running container to its end with `cicada-server logs -f`, stops with exit code 0, and
  starts again on PostgreSQL without the socket, as the user `cicada` and with a token. The class's hook and the suite's
  teardown remove the project with its volumes, the containers named `cicada-rs-e2e-server-job-*` and the tag. Run only
  this class with `CICADA_E2E_ONLY=StockServerDockerTest` (the stack still comes up first).

## Run the suite

Needs a running Docker (OrbStack, Docker Desktop, Colima, …) with the `docker compose` plugin, and free ports
9081–9084, 9090, 9091, 9095 and 25432. Port 9092 is avoided because Kafka commonly uses it.

```sh
CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture
```

The gate checks first that Docker has enough free memory. The command above skips that check. On a machine that shares
its Docker with other projects, run it by hand before the suite: it waits up to 15 minutes for room, and fails when
there is none.

```sh
python3 scripts/docker_memory.py
```

Only one run is active on a machine, as every run uses the same names and ports. A second one, also from another
worktree, waits until the first has torn its stack down, and prints which process it waits for:

```text
E2E: waiting for another E2E run on this machine to end: process 4711, since 14:22:53, in /home/me/cicada.rs
```

It gives up with an error after 30 minutes. The lock is on the file `~/.cache/cicada-rs-e2e.lock` and goes with its
process, so a killed run blocks nobody and the file never needs deleting. A stack you drive by hand (below) does not
hold the lock: a run takes it down.

Without `CICADA_E2E=1` the suite's one test returns at once, so `cargo test --workspace` needs no Docker.

On Colima, containers see only the folders the profile mounts: by default the home folder, and not the temp folder
of macOS. The agent run class mounts temp folders into containers, so point `TMPDIR` at a folder under a mounted
path for the run:

```sh
mkdir -p ~/.cache/cicada-tmp
TMPDIR=~/.cache/cicada-tmp CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture
```

Colima gives containers the name `host.docker.internal`, as Docker Desktop and OrbStack do.

The test waits for another run, removes leftovers of an aborted run, builds the image (`docker build -f
sample-service/Dockerfile -t cicada-rs-sample:e2e .`) and the agent images (the `command`, `claude-code` and `door`
targets of `images/agent/Dockerfile`, and `e2e/images/fake-claude`, whose build installs curl from Debian's apt mirror
and so needs network access) and the stock server's image, starts the compose stack once, runs the classes in a fixed
order (API, examples, ordering under load, kill / pause / stop a node mid-turn, outcomes while a node is killed,
PostgreSQL stopped and started again, full cluster restart, SQLite node, sample HTTP executor, Docker containers, object
stores, agent runs, agent runs of the stock server, flows across languages, the stock server), and always removes every
container and volume afterwards: at the end of the run, while unwinding from a panic, and on Ctrl-C. Every test is
bounded by 4 minutes. A run takes about 8 minutes, plus the first image builds, which compile the workspace and
`cicada-sandbox` in Docker. `--nocapture` shows progress (`E2E: PASS …` per test); without it the output appears only
when the suite fails.

Container logs of every run are saved to `target/e2e-logs/` before teardown (`compose-<time>.log`,
`sqlite-<time>.log`, `executor-<time>.log`, `stock-server-<time>.log`, `cicada-rs-e2e-agent-stock-node-<time>.log` and
`…-runner-<time>.log`).

To remove what an aborted container, object store or agent run class left by hand:

```sh
docker rm -f -v $(docker ps -aq --filter label=cicada-rs-e2e=containers)
docker network rm $(docker network ls -q --filter label=cicada-rs-e2e=containers)
docker volume rm $(docker volume ls -q --filter label=cicada-rs-e2e=containers)
docker rm -f -v $(docker ps -aq --filter name=^cicada-rs-e2e-agent-)
docker network rm $(docker network ls -q --filter name=^cicada-rs-e2e-agent-)
docker compose -p cicada-rs-e2e-server -f images/server/compose.yml --profile postgres down -v
docker rm -f -v $(docker ps -aq --filter name=^cicada-rs-e2e-server-job-)
docker image rm cicada-rs-e2e-server:e2e
```

Useful variations:

```sh
CICADA_E2E=1 CICADA_E2E_ONLY=NodeFaultTest cargo test -p cicada-e2e -- --nocapture   # one class (the stack still comes up)
CICADA_E2E=1 CICADA_E2E_ONLY=NodeFaultTest::kill cargo test -p cicada-e2e -- --nocapture   # tests whose Class::test name contains this
CICADA_DOCKER=/path/to/docker CICADA_E2E=1 cargo test -p cicada-e2e                   # another docker CLI
```

## Drive the stack by hand

```sh
docker compose -f e2e/docker-compose.yml up -d --build --wait
curl -s localhost:9081/health
```

Fault scenarios (what the suite automates):

```sh
# A slow turn, then kill its node mid-turn; another node re-runs it after the lease TTL (attempt 2).
curl -s -X PUT localhost:9084/actors/e2e.slow/demo -H 'Content-Type: application/json' -d '{"state":{}}'
curl -s -X POST localhost:9084/actors/e2e.slow/demo/messages -H 'Content-Type: application/json' \
  -d '{"type":"Sleep","payload":{"millis":8000,"label":"demo"}}'          # note the "id"
curl -s localhost:9084/messages/<id>                                       # "status":"running","node":"node-2"
docker compose -f e2e/docker-compose.yml kill -s SIGKILL node-2            # or: pause node-2 / stop node-2
curl -s localhost:9084/messages/<id>                                       # later: "done", "attempt":2
docker compose -f e2e/docker-compose.yml up -d --wait                      # bring node-2 back (unpause for pause)
```

Shorter or longer timings: `LEASE_TTL=10s docker compose -f e2e/docker-compose.yml up -d --wait` (the compose file
passes the variable of the shell on as `CICADA_LEASE_TTL`; so do `POLL_INTERVAL` and `SHUTDOWN_GRACE_PERIOD`).

## Telemetry

`docker-compose.otel.yml` adds Grafana's all-in-one OpenTelemetry image and makes every node export traces and
metrics to it:

```sh
docker compose -f e2e/docker-compose.yml -f e2e/docker-compose.otel.yml up -d --build --wait
open http://localhost:3001     # Grafana: Explore → Tempo (traces) or Prometheus (cicada_turn_duration, cicada_message_lag)
docker compose -f e2e/docker-compose.yml -f e2e/docker-compose.otel.yml down -v
```

## Clean up

After an aborted run, or when done driving by hand:

```sh
docker compose -p cicada-rs-e2e -f e2e/docker-compose.yml down -v --remove-orphans
docker rm -f -v cicada-rs-e2e-sqlite cicada-rs-e2e-auth
docker rm -f -v cicada-rs-e2e-exec-server cicada-rs-e2e-executor
docker network rm -f cicada-rs-e2e-executor
docker volume rm -f cicada-rs-e2e-sqlite-data
```

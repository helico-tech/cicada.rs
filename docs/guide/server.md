# The stock server: a node without Rust

`cicada-server` is a Cicada node that is ready to run. It has the store, the HTTP API, the ready-made actors, the runs
of your flows, a container runner and, with a catalog, [agent runs](#run-agents). Your own actors run in workers that
connect to it over HTTP, such as [one in TypeScript](typescript.md#write-an-actor-in-typescript). So a team that writes
no Rust needs no binary of its own.

[Write your own binary](app.md) when you want one of these:

- actors or flows in Rust that run in the node itself;
- a container job with secrets, mounts, networks, input files or progress ([define a job](containers.md#define-a-job));
- agent runs with a [policy of your own](agents.md#the-run-spec-and-its-catalog) or with tools that your own node runs;
- [node-down alerts](actors.md#node-down-alerts), which need code of the host;
- a login of your own, or routes of your own.

It is a small step: the whole server is one list of `App::host` calls in
[`crates/cicada-server/src/main.rs`](../../crates/cicada-server/src/main.rs).

## Start it while you develop

Build the image once, from a checkout of the release that your package has:

```sh
git clone --depth 1 --branch v0.43.0 https://github.com/helico-tech/cicada.rs.git
docker build -t cicada-server -f cicada.rs/images/server/Dockerfile cicada.rs
```

Then start a node on `http://127.0.0.1:8080`:

```sh
docker run --rm -p 127.0.0.1:8080:8080 cicada-server dev --listen 0.0.0.0:8080
```

With Rust on your machine, use the binary instead. It finds your Docker by itself, so it also runs containers:

```console
$ cargo install --path cicada.rs/crates/cicada-server
$ cicada-server dev
Listening on http://127.0.0.1:8080
Store: /home/me/myapp/.cicada/dev.db
```

`dev` needs no setting and no token, and takes a changed contract of your worker without a higher version. The store is
in the folder where you start it, or in the container above, which `--rm` removes with it. [Start a node while you
develop](app.md#start-a-node-while-you-develop) has the rest. Now start your worker with this address.

### Start it from a program

A test can start a node of its own:

1. Make a temporary folder and run `cicada-server dev --listen 127.0.0.1:0` in it. Port `0` takes a free port.
2. Read its standard output up to the line that starts with `Listening on `. The rest of the line is the address, such as
   `http://127.0.0.1:54321`. Lines of the log can come before it. Go on reading, or the node stops when the pipe is full.
3. The node answers from that line on, and `GET /ready` gives 200.
4. Send it SIGTERM and wait for its end, with exit code 0. Then delete the folder: the store in `.cicada` is all that
   the node wrote.

In a TypeScript test, [`startDevNode`](typescript.md#start-a-node-in-a-test) does these steps.

## Run it as a service

[`images/server/compose.yml`](../../images/server/compose.yml) runs the image with Docker Compose, from the checkout:

```sh
docker compose -f images/server/compose.yml up -d
```

It listens on `127.0.0.1:8080` only, or on the port of `CICADA_PORT`, and keeps its SQLite store in a volume. For
PostgreSQL, start the second service too and point the node to it. A server of your own must be PostgreSQL 12 or later:

```sh
CICADA_STORE=postgres://cicada:cicada@postgres/cicada \
  docker compose -f images/server/compose.yml --profile postgres up -d
```

The server opens as many connections to PostgreSQL as it needs, 22 by default. Set `CICADA_STORE_POOL_SIZE` when your
database allows fewer; the server then warns at its start.

**This file runs without tokens, for development on your own machine.** Every program that reaches the port can do
everything. That is why the port is open on `127.0.0.1` only. For anything else, set tokens first.

### Set the tokens

`serve` starts only with a token, or with `CICADA_NO_AUTH=true` as in the compose file. Make a secret text of at
least 32 characters, in ASCII, for each scope that you need, and turn the opt-out off:

```sh
export CICADA_OPERATOR_TOKEN=$(openssl rand -hex 32)   # every route: your scripts and the command line
export CICADA_WORKER_TOKEN=$(openssl rand -hex 32)     # what a worker needs, and a program that starts work
export CICADA_READ_TOKEN=$(openssl rand -hex 32)       # only looks: a dashboard, a colleague
CICADA_NO_AUTH=false docker compose -f images/server/compose.yml up -d
```

A worker gets the second one as its `CICADA_TOKEN`, a caller of the command line the first.
[Authentication](app.md#authentication) lists what each scope may do.

Only then open the port to other machines, by changing `127.0.0.1` under `ports` in the file. The server speaks plain
HTTP: put it behind a proxy with TLS.

**The read token opens every state and every message, with the secrets in them.** It cannot change anything, but it is
not for guests.

**Several tokens, with names.** Each variable takes one or more tokens with commas, and each may have a name, as
`name:token`. Any name [of a line of `App::tokens`](app.md#authentication) will do:

```sh
export CICADA_OPERATOR_TOKEN="arjan:$(openssl rand -hex 32),deploy:$(openssl rand -hex 32)"
```

**A client gets one token, without its name**: the part after the colon, up to the comma. So keep each token apart too,
as the whole variable is no token any more. The name shows in the log: [who changed what](app.md#who-changed-what).
A token that is in the variables for reading and for a worker has both scopes, which is what a program needs that sends
a message and waits for its outcome. **So a token cannot have a comma, a colon or a space**; those of `openssl rand`
have none of them.

**To replace a token** without a break, give both for a while:

1. Start the server again with `CICADA_WORKER_TOKEN=vm1:<new>,vm1:<old>`. With several nodes restart them one by
   one; [every node must run 0.42.0 for it](../how-to/upgrading.md#after-the-last-node-of-0420).
2. Give the clients the new token.
3. Start the server again with the new one alone.

### A node, a runner and an app

A worker token reaches every type, also the containers. To give a program less, write after its token which types it
runs and which it only starts. Three processes, for example:

| Process | It runs | Its token |
| --- | --- | --- |
| The node, `cicada-server serve` | the ready-made actors and the containers | none: it checks those of the others |
| The runner, a worker of yours | the flow `jobs.build`, whose steps run containers | no words: it is trusted and reaches every type |
| The app, a worker of yours | its own flows and actors, which start builds and wait for them | `hosts=shop.* calls=jobs.build` |

```sh
export RUNNER=$(openssl rand -hex 32) SHOP=$(openssl rand -hex 32)
export CICADA_OPERATOR_TOKEN=$(openssl rand -hex 32)
export CICADA_WORKER_TOKEN="runner:$RUNNER, shop:$SHOP hosts=shop.* calls=jobs.build"
cicada-server serve --store cicada.db
```

**Write the quotes.** Without them the shell cuts the text at the first space: the server does not start with the line
above, but it does with a limited token that comes first or alone, and then without its limit. The log of the start
counts the limited tokens: `1 of 2 worker tokens limited to types`.

Give the runner `$RUNNER` and the app `$SHOP` as their `CICADA_TOKEN`, without the words. The app starts a build, waits
for it and cancels it, with [`step.requestFlow`](typescript.md#ask-an-actor-or-another-flow) in a flow or
[`cicada.flow`](typescript.md#run-a-flow-from-a-client) in other code. It cannot start a container of its own, run a
turn of a build or read what each step of a build gave.

- **`hosts=`** takes a type, or `shop.*` for those below `shop.`. **`calls=`** takes whole names only. Repeat a word for
  more types. A token without words is not limited.
- Such a token is in `CICADA_WORKER_TOKEN` alone. The server does not start with a word that it does not know, or with a
  word that has no token before it, as when `$SHOP` is empty.
- **To limit the runner too**, give it `calls=` for each type that asks for a build, such as `shop.checkout`, as the end
  of a build goes to the one that asked. Without it the build is `done` and the one that asked goes on waiting. The turn
  that sends the end is then among the [failed messages](../operations.md#retry-after-an-incident): correct the words,
  start the server again and retry that message. It also needs `hosts=jobs.build` and `calls=cicada.container`.
- **A type in `calls=` acts with the rights of its host, and a limit is per type and not per key.** Every ready-made
  actor of this server can send to actors of other types for you. Read
  [what a limit is not](app.md#what-a-limit-is-not) before you name one.
- Run the three as different users of the machine. The app must not read the store, the Docker socket or the environment
  of the others.

### Without Compose

The image runs `serve`, listens on port 8080, keeps its store in the volume `/data` and runs as the user `cicada`, uid
10001:

```sh
docker run -d --name cicada -p 127.0.0.1:8080:8080 -v cicada-data:/data -e CICADA_OPERATOR_TOKEN cicada-server
docker exec cicada cicada-server get actors --token "$CICADA_OPERATOR_TOKEN"
```

The second line works while the variable holds one token without a name. Else give `--token` one token alone.

Every other [command](../reference/server.md) works in place of `serve`. Start a container that runs `worker` with
`--no-healthcheck`: the health check of the image asks the HTTP API, which a worker does not serve, so Docker would show
the container as unhealthy. `docker stop` gives running turns 3 seconds: for longer turns set
`CICADA_SHUTDOWN_GRACE_PERIOD` and the stop timeout of Docker together. [Operations](../operations.md) covers deploying,
more than one node, and upgrades.

## The settings

The server reads the [variables of every node](app.md#settings), such as `CICADA_STORE` and `CICADA_LISTEN`, and these:

| Variable | What it sets | Default |
| --- | --- | --- |
| `CICADA_CONTAINER_IMAGES` | [The images that may run](#who-can-run-what), with commas, or `none` | every image |
| `CICADA_CONTAINER_PREFIX` | The start of the containers' names; give each server on one Docker its own | `cicada-` |
| `CICADA_OUTPUTS` | [Where logs and files of containers are kept](#keep-logs-and-files): a folder, `s3://bucket/prefix` or `none` | `/data/outputs` in the image, else `none` |
| `CICADA_OUTPUTS_KEEP_DAYS` | How many days they are kept | `30` |
| `CICADA_AGENTS` | [The catalog of the agent runs](#run-agents), a TOML file | none, and no agent runs |
| `CICADA_AGENTS_SECRETS` | The folder with the secrets that the catalog names, a file for each | none |
| `CICADA_OPERATOR_TOKEN` | [The tokens](#set-the-tokens) for every route, with commas | none |
| `CICADA_WORKER_TOKEN` | The tokens for what a worker needs | none |
| `CICADA_READ_TOKEN` | The tokens for every route that reads | none |

`dev` reads the first six. A blank variable counts as unset, and one that cannot be used stops the start with an error
that names it.

## List the runs of your flows

The server lists the runs of every flow that a worker registered. There is nothing to set:

```console
$ cicada-server run flows.onboarding/user-42 --input '{"email":"a@example.com"}'
$ cicada-server get runs --status failed
$ curl 'http://localhost:8080/flows?type=flows.onboarding&status=failed'
```

[Flow runs over HTTP](http.md#list-and-count-runs) has the filters, the counts and the routes to start, read, signal,
cancel and retry a run. [List the runs](actors.md#list-the-runs) says what a run in the list holds.

## Run containers

The server hosts the ready-made container job, `cicada.container`: a flow asks it by message to run an image, and gets
the exit code and the end of the log. [Run a container in one call](containers.md#run-a-container-in-one-call) says what
a request can hold.

It lists these jobs too, with how each ended ([see container jobs](containers.md#see-container-jobs-over-http)):

```console
$ cicada-server get containers --status failed
$ cicada-server get container cicada.container/build-42
$ cicada-server logs -f cicada.container/build-42
```

`logs` prints [the log of a job](containers.md#read-the-log-of-a-job), and with `-f` each new line until the job has
ended. When a container is gone, its whole log is still there if the server [keeps logs and
files](#keep-logs-and-files). Else the last lines are left, at most 200.

The binary uses the Docker that your `docker` command uses, and starts without it too. The image needs the Docker socket,
which a second file gives it:

```sh
docker compose -f images/server/compose.yml -f images/server/compose.docker.yml up -d
```

**Only for development on your own machine, as it is.** The two files together give a node without tokens your Docker:
every program that reaches `127.0.0.1:8080` can run any image. For anything else, [set the tokens](#set-the-tokens)
first, in the same way:

```sh
CICADA_NO_AUTH=false docker compose -f images/server/compose.yml -f images/server/compose.docker.yml up -d
```

With the second file the node runs as root in its container, as the group of the socket differs per machine. Who has the
socket is root on that machine anyway. The files of the store are then root's: to go back to the first file alone, give
them back with `docker compose -f images/server/compose.yml run --rm --user root --entrypoint chown cicada -R cicada
/data`.

### Keep logs and files

The image keeps the log of every container, and the files that a request asks for, in `/data/outputs` of its volume. The
binary keeps nothing until you name a place:

```sh
CICADA_OUTPUTS=./outputs cicada-server dev
```

Ask for files with `outputs`, the path of a folder or of one file in the container. In a
[TypeScript flow](typescript.md#run-a-container):

```ts
const end = await step.container("report", {
  image: "alpine:3",
  cmd: ["sh", "-c", "mkdir /out && echo 'all well' > /out/report.txt"],
  outputs: "/out",
});
```

They are stored when the container ends, also when it failed. Then read them, and the log, when the container is gone:

```console
$ cicada-server get containers
$ cicada-server logs cicada.container/build-42
$ cicada-server get files cicada.container/build-42
$ cicada-server download cicada.container/build-42 /out/report.txt
```

- **A job keeps at most** 64 MiB of files in 1,000 files, and 64 MiB of log in 100,000 lines. What does not fit is left
  out, and [the end of the job](containers.md#outputs-at-the-end) says so.
- **They stay for 30 days after their last change**, or for `CICADA_OUTPUTS_KEEP_DAYS`. That is most often the end of the
  job, whether or not somebody has read them. The server looks at its start and then each hour. Deleting a job does not
  remove them earlier.
- **What a job stored stays as long as the job has not ended**, however old it is. The same holds for the containers of
  an agent run that goes on. Only on a disk that is full at the start does the server remove by age alone, and then too
  it leaves everything of agent runs.
- **`CICADA_OUTPUTS=none`** keeps nothing, and removes nothing either. Delete the folder yourself when you no longer
  need what is in it.
- **A `read` token opens all of it**, with the secrets that a program printed.
- **The server checks the place at its start**, and stops with an error when it cannot write to the one you set. When it
  cannot write to `/data/outputs` of the image, it logs a warning and keeps nothing new. It still removes what is old,
  so a volume that was full can have room at the next start. With [a catalog](#run-agents) it stops with an error there
  too, as agent runs need the place.

**With more than one node, use an S3 bucket.** A folder is of one node, and of the [workers next to
it](#containers-in-a-process-of-their-own): a node on another machine cannot show what is in it. On PostgreSQL the
server warns about a folder. Set the same on every node:

```sh
CICADA_OUTPUTS=s3://acme-cicada/prod
AWS_REGION=eu-west-1
AWS_ACCESS_KEY_ID=…
AWS_SECRET_ACCESS_KEY=…
```

**Never give two separate servers one address.** The nodes on one PostgreSQL store, with their workers, are one server
and share it. Another server, such as that of your tests, gets a prefix of its own: `s3://acme-cicada/test`. Two servers
on one address remove each other's outputs: a job with the same key empties what the other one stored, and the shortest
`CICADA_OUTPUTS_KEEP_DAYS` counts for both. The same holds for a folder.

A role of the machine works in place of the keys. For another store than that of AWS, such as MinIO, add
`AWS_ENDPOINT_URL`, and `AWS_ALLOW_HTTP=true` when it has no TLS. It must refuse to overwrite an object that is there
when it is asked to (`If-None-Match: *`): the check at the start tries that. The compose file passes `CICADA_OUTPUTS`
on; add the `AWS_…` variables to its `environment` yourself.

### Who can run what

**Who holds an operator or a worker token of this server can run any program in a container on that Docker**, with a
network. A read token cannot, nor a worker token that is [limited](#a-node-a-runner-and-an-app) to other types. A
request cannot ask for more than a plain container: it has no mounts, no choice of network and no privileges, and the
server ignores such members. Its `outputs` name a path in the container, never one on the machine. That is why every
image may run by default.

To allow fewer images, name them:

```sh
CICADA_CONTAINER_IMAGES='alpine:3,ghcr.io/acme/*' cicada-server dev
```

An entry is a whole name, any tag of one (`rust:*`) or everything below a path (`ghcr.io/acme/*`). `none` allows no
image. Another image ends its container `failed`, with a reason that names it. At its start the server logs a line when
every image may run.

### Containers in a process of their own

The node need not have a Docker. Leave the container type out there, and run it as a worker that has one, on the same
machine or on another:

```sh
cicada-server worker --server https://cicada.internal --types cicada.container   # with CICADA_TOKEN, a worker token
```

On the node, give `serve` the [`--types`](app.md#commands) it hosts, without `cicada.container`.

To [keep logs and files](#keep-logs-and-files), give the worker and the node the same `CICADA_OUTPUTS`: the worker writes
there, and the node reads. Only the node removes what is old, so nothing does in a place that only the worker names.
When you set `CICADA_CONTAINER_PREFIX`, give both the same one too.

- **On one machine this can be a folder.** Give both its full path. Both must be able to write there: run them as one
  user, or give the folder to a group that both are in, with `chmod 2770` on it and `umask 007` before each start.
- **On two machines use one `s3://` address.**
- **When the two do not share the place, the node has less to show**: `cicada-server get files` says that the job left no
  files or that they are in an output store that the server does not read, and `logs` has at most the last 200 lines of a
  job that has ended. Nothing checks this for you.

## Run agents

An [agent run](agents.md) puts Claude Code or a plain command in a container that reaches only what you allow, and gives
back one answer. Name a catalog, and the server hosts these runs as the flow `cicada.agent-run`. The catalog says what a
run may use. This is all that a command needs, with an image that you [built for
it](agents.md#build-an-agent-image):

```toml
# agents.toml
[images.scanner]
reference = "scanner:1"
pull = "never"

[limits]
default = { time = "PT5M", cpuMillis = 1000, memoryBytes = 1073741824, outputBytes = 104857600 }
max = { time = "PT1H", cpuMillis = 2000, memoryBytes = 4294967296, outputBytes = 1073741824 }
```

A run that reaches a host needs [`[door]`](agents.md#the-door-section) too, and Claude Code needs `[door]` and
[`[llm]`](agents.md#the-llm-section). [The run spec and its catalog](agents.md#the-run-spec-and-its-catalog) has every
section. While you develop, one process is enough:

```sh
CICADA_AGENTS=agents.toml CICADA_OUTPUTS=./outputs cicada-server dev
```

- **`CICADA_OUTPUTS` must name a place**, as a run keeps its log and its `/out` there.
- **`CICADA_AGENTS_SECRETS` is a folder with one file for each secret** that the catalog names, such as the key of the
  LLM. The name of the file is that of the secret. The start logs a warning for each one that it cannot read. You can
  add the file later, and a run that needs it fails until then.
- **A catalog that cannot be used stops the start**, with an error that names the entry. A change of the file counts from
  the next start.
- The containers of the runs are named `cicada-agent-…`, after `CICADA_CONTAINER_PREFIX`. When you set it, give the node
  and its runner the same one: the node knows by the name what belongs to an agent run.
- **With the compose file** set both variables to paths in the container, and mount the files there. It passes them on.

### A runner for the agents

For anything else, give Docker and the secrets to a process of their own, the runner. The node then has neither, and
the app that asks for a run has only its token:

```sh
export RUNNER=$(openssl rand -hex 32) APP=$(openssl rand -hex 32)
export CICADA_OPERATOR_TOKEN=$(openssl rand -hex 32)
export CICADA_OUTPUTS=/srv/cicada/outputs        # one folder, for the node and the runner

# The node, without Docker.
CICADA_WORKER_TOKEN="runner:$RUNNER, app:$APP calls=cicada.agent-run" \
  cicada-server serve --store cicada.db --types none

# The runner, which has Docker, the catalog and the secrets.
CICADA_TOKEN=$RUNNER CICADA_AGENTS=agents.toml CICADA_AGENTS_SECRETS=/srv/cicada/secrets \
  cicada-server worker --server http://127.0.0.1:8080
```

Start the node first. `--types none` leaves every actor to the workers, and the runner hosts those of the table below.
[Containers in a process of their own](#containers-in-a-process-of-their-own) says how the two share the folder, and how
you see that they do not. Run the node, the runner and the app as different users of the machine.

**The app starts a run** with `$APP` as its `CICADA_TOKEN`, as [any flow](typescript.md#run-a-flow-from-a-client):

```ts
import { Cicada } from "@helico-tech/cicada";

const cicada = new Cicada("http://127.0.0.1:8080", { token: process.env.CICADA_TOKEN });
const run = cicada.agentRun("scan-42");
await run.start({
  author: { id: "app" },
  spec: { image: "scanner", prompt: "", harness: { kind: "command", argv: ["scan", "/in"] } },
});
const end = await run.result({ timeoutMs: 600_000 });
```

`end.output` is the [`RunEnd`](agents.md#how-a-run-ends), with how the run ended and its result. A start is a
`NotFoundError` until the runner has connected once, as the runner registers the type. `run` also follows, reads and stops
the run: [run an agent from TypeScript](typescript.md#run-an-agent).

- **The catalog holds for every app with such a token.** The app writes the `author` of a run itself, so allow in the
  catalog only what each of these apps may ask for.
- **A run uses the models that it names**, and each must be in the catalog: [the models of a
  run](agents.md#the-models-of-a-run). `countsIncomplete` in its end says that its costs may be higher than counted.
- **The thoughts of the model are in the log and the files.** To keep none, set `keepThoughts = false` in the `[llm]`
  section: [keep no thoughts](agents.md#keep-no-thoughts).
- **The log of a run is stored while it goes on**, some 2 seconds late. Its containers are in `cicada-server get
  containers`, and `cicada-server logs` prints the log of one. An operator or a read token opens these, and that of the
  app does not.
- **The app follows, reads and stops its runs over HTTP**, with `$APP`:
  [the next section](#follow-and-stop-a-run). The node needs no catalog for that.
- **The log and the files stay for 30 days after the last write to them**, most often at the end of the container, or
  for `CICADA_OUTPUTS_KEEP_DAYS` of the node. Those of a run that goes on always stay. While a run waits without a
  container, such as when the runner is off, nothing of any agent run is removed.
- **A runner or a node that stops loses no run.** Start it again, and the run goes on with the same container.

### Follow and stop a run

Every server has these routes, with a catalog or without one. This is what the app can ask the node for the run
`scan-42`:

```sh
run=http://127.0.0.1:8080/agent-runs/cicada.agent-run/scan-42
curl -N $run/transcript -H "authorization: Bearer $APP"                         # what the agent does, as it does it
curl $run/files -H "authorization: Bearer $APP"                                 # what it left in /out
curl -OJ "$run/files/content?path=report.json" -H "authorization: Bearer $APP"  # one of these files
curl -X POST $run/stop -H "authorization: Bearer $APP"                          # stop the agent
```

- **An event of the transcript comes at most about 4 seconds late** when a runner has the container, and well under a
  second from `cicada-server dev` with a catalog. There the first events of a run can take up to 2 seconds. When the
  connection breaks, go on with `-H "last-event-id: <the last id>"`.
- **A stopped run ends as always**, with the outcome `stopped`, the files that the agent left and what it cost. When the
  run has not asked for its container yet, as without a runner, the stop is a `409`: cancel the run.
- **The node needs the `CICADA_OUTPUTS` of the runner** for the transcript and the files. Without one they are a `503`.
  When it names another place, the transcript stays empty and so does the list of files. The `end` of the transcript
  then has `{"cut": true}`.
- **A token with `calls=cicada.agent-run` reads and stops every agent run whose key it knows**, also those of another
  app.

[A run over HTTP](agents.md#a-run-over-http) has the events, the headers and the errors.

## The actors it hosts

Send to these from any worker or client. The server creates none of them: create the ones you use.

| Type | What it does |
| --- | --- |
| [`cicada.supervisor`](actors.md#supervisor) | Starts its children and restarts one that is at fault |
| [`cicada.dead-letters`](actors.md#dead-letters) | Keeps failed messages, to send again or discard; at most 1,000 |
| [`cicada.topic`](actors.md#topic) | Sends each published message to its subscribers |
| [`cicada.scheduler`](actors.md#scheduler) | Sends a message on a schedule |
| [`cicada.rate-limiter`](actors.md#rate-limiter) | Sends messages on at a rate |
| [`cicada.debouncer`](actors.md#debouncer) | Sends the last message of a burst |
| [`cicada.batcher`](actors.md#batcher) | Collects items and sends them as one batch |
| [`cicada.heartbeat-watch`](actors.md#heartbeat-watch) | Sends an alarm when a beat does not come in time |
| [`cicada.permits`](actors.md#permit-pool) | Lets a fixed number of jobs run at once |
| [`cicada.placement`](actors.md#placement-pool) | Gives work a place on a machine that has room |
| [`cicada.job-graph`](actors.md#job-graph) | Runs jobs in the order of their needs |
| [`cicada.event`](actors.md#event) | Starts a run of each subscribed flow |
| [`cicada.container`](containers.md#run-a-container-in-one-call) | Runs a container |
| [`cicada.agent-run`](#run-agents) | Runs an agent; only with `CICADA_AGENTS`, as the next two |
| [`cicada.agent-container`](agents.md#running-a-run) | The container of a run, which the run starts itself |
| [`cicada.agent-run.door`](agents.md#the-runs-door) | The door of a run, which the run starts itself |

[The contracts](../reference/contracts/) have the exact state and messages of each.

# The stock server: a node without Rust

`cicada-server` is a Cicada node that is ready to run. It has the store, the HTTP API, the ready-made actors, the runs
of your flows and a container runner. Your own actors run in workers that connect to it over HTTP, such as
[one in TypeScript](typescript.md#write-an-actor-in-typescript). So a team that writes no Rust needs no binary of its
own.

[Write your own binary](app.md) when you want one of these:

- actors or flows in Rust that run in the node itself;
- a container job with secrets, mounts, networks, files or progress ([define a job](containers.md#define-a-job));
- [agent runs](agents.md) or [node-down alerts](actors.md#node-down-alerts), which need code of the host;
- a login of your own, or routes of your own.

It is a small step: the whole server is one list of `App::host` calls in
[`crates/cicada-server/src/main.rs`](../../crates/cicada-server/src/main.rs).

## Start it while you develop

Build the image once, from a checkout of the release that your package has:

```sh
git clone --depth 1 --branch v0.41.0 https://github.com/helico-tech/cicada.rs.git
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
a message and waits for its outcome. **So a token cannot have a comma or a colon**; those of `openssl rand` have
neither.

**To replace a token** without a break, give both for a while:

1. Start the server again with `CICADA_WORKER_TOKEN=vm1:<new>,vm1:<old>`. With several nodes restart them one by
   one; [every node must run 0.42.0 for it](../how-to/upgrading.md#upgrade-to-0420).
2. Give the clients the new token.
3. Start the server again with the new one alone.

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
| `CICADA_OPERATOR_TOKEN` | [The tokens](#set-the-tokens) for every route, with commas | none |
| `CICADA_WORKER_TOKEN` | The tokens for what a worker needs | none |
| `CICADA_READ_TOKEN` | The tokens for every route that reads | none |

`dev` reads the first two. A blank variable counts as unset, and one that cannot be used stops the start with an error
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
ended. The server stores no logs: once a container is gone, the last lines are left, at most 200. It stores no
[files of a job](containers.md#download-the-files-of-a-job) either, so `get files` lists none.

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

### Who can run what

**Who holds an operator or a worker token of this server can run any program in a container on that Docker**, with a
network. A read token cannot. A request cannot ask for more than a plain container: it has no mounts, no choice of
network and no privileges, and the server ignores such members. That is why every image may run by default.

To allow fewer images, name them:

```sh
CICADA_CONTAINER_IMAGES='alpine:3,ghcr.io/acme/*' cicada-server dev
```

An entry is a whole name, any tag of one (`rust:*`) or everything below a path (`ghcr.io/acme/*`). `none` allows no
image. Another image ends its container `failed`, with a reason that names it. At its start the server logs a line when
every image may run.

### Containers on another machine

The node need not have a Docker. Leave the container type out there, and run it as a worker on the machine that has one:

```sh
cicada-server worker --server https://cicada.internal --types cicada.container   # with CICADA_TOKEN, a worker token
```

On the node, give `serve` the [`--types`](app.md#commands) it hosts, without `cicada.container`.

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

[The contracts](../reference/contracts/) have the exact state and messages of each.

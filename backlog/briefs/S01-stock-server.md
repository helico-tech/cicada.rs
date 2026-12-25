# S01 — The stock server: a node that needs no Rust, as a binary and an image

Source: the TypeScript plan (ADR 0108, decision 7). This task needs a design first. It comes after C02, F02, F08
and D02.

## Problem

A team that writes its actors and flows in TypeScript still needs a node: the store, the HTTP API, the ready-made
actors and something that runs containers. Today that means writing a Rust binary. The stock `cicada` binary
(`crates/cicada-app/src/main.rs`) hosts no type, and `serve` and `worker` exist only on a binary that called
`App::host` (`crates/cicada-app/src/command.rs:67-91`, `src/lib.rs:540`).

A node does not need a worker's types compiled in: a worker registers each contract with `PUT /types/{name}`
(`crates/cicada-axum/src/routes.rs:408`, `handlers::register_type`, `src/handlers.rs:757`).

## Change

A binary crate `crates/cicada-server`, binary `cicada-server`: an `App` that

- hosts the ready-made actors that need no type of the host's (the design lists which of
  `crates/cicada-actors` those are, and what the others would need);
- hosts the ready-made container job of C02, with `DockerRuntime::new()` (C01), so that a node without Docker still
  starts;
- serves the flow routes of F02 and declares `cicada.flow-runs` for the flow names its settings list (F08);
- has `dev` (D02), `serve` and the operator commands.

And an image, `images/server/Dockerfile`, built from the repository root like `images/agent`, with a compose file
that starts it on SQLite with a volume and, as a second service, PostgreSQL.

Found by F08: an `App` without any `App::host` has no `serve`, so this binary hosts at least one type, and a flow given by
name is an external source of the projection (`Projection::external_sources`), which `App` accepts.

The design decides the settings (flow names, the container job's prefix and image limit, mounting the Docker
socket into the image), what the image's default command is, and how the gate's dependency checks
(`scripts/ci/dependency-trees.sh`) treat the new crate.

## Done when

- [x] A test: `cicada-server dev` starts in an empty folder; a worker of another process registers a type over HTTP
      and its actors run (the conformance worker, `cicada-conformance-app worker --server …`, will do).
- [x] A test: a flow registered by name shows in `get rows cicada.flow-runs`.
- [x] An E2E class builds the image, starts it and runs a container job through it. Name the class.
- [x] `docs/reference/cli.md` covers the binary, or a second generated file does, checked for drift.
- [x] `docs/guide/app.md` or a new `docs/guide/server.md` says what the stock server is, when to write your own
      binary, and how to run the image. `AGENTS.md` has its row in the map.

## Check

```sh
cargo test -p cicada-server --all-features
bash scripts/ci/dependency-trees.sh
CICADA_E2E=1 CICADA_E2E_ONLY=<the class> cargo test -p cicada-e2e -- --nocapture
```

## Out of scope

Publishing the image to a registry: the owner's step.

## Design

**As a user runs it.** On your own machine, without a setting:

```console
$ CICADA_FLOWS=flows.onboarding cicada-server dev
Listening on http://127.0.0.1:8080
$ node worker.ts                                       # another terminal: a TypeScript worker, on the same address
$ cicada-server run flows.onboarding/user-42 --input '{"email":"a@example.com"}' --wait
$ cicada-server get rows cicada.flow-runs
```

As an image, from the repository root (or `docker build -f images/server/Dockerfile <git URL>#vX.Y.Z`, without Rust):

```sh
docker compose -f images/server/compose.yml up                                             # SQLite on a volume
CICADA_STORE=postgres://cicada:cicada@postgres/cicada \
  docker compose -f images/server/compose.yml --profile postgres up                        # PostgreSQL
docker compose -f images/server/compose.yml -f images/server/compose.docker.yml up         # and it runs containers
```

**The crate.** `crates/cicada-server` is a binary only: `src/main.rs` builds the `App`, `src/settings.rs` reads the
settings. It turns on `sqlite`, `postgres` and `tui`, merges `flow_routes` and has `dev`, `serve`, `worker` and the
operator commands. `cicada-server worker --server <url> --types cicada.container` comes for free: containers on another
machine than the node.

**What it hosts.** Each with its defaults; it creates no actor and sets no watch, that is the user's.

- Hosted: `cicada.` `supervisor`, `dead-letters`, `topic`, `scheduler`, `rate-limiter`, `debouncer`, `batcher`,
  `permits`, `placement`, `job-graph`, `heartbeat-watch`, `event`, and the job `cicada.container` on
  `DockerRuntime::new()`.
- Not hosted: `cicada.node-down` needs a reader on the node's own store when it is built, which `App` gives only after
  the start; `cicada.tool-inbox` and agent runs need the host's catalog and tools; a flow needs its code.

**Settings.** Variables only, as `App` takes no flags of a host for `serve`. The help of the three node commands lists
them. All others are those of `App` (`CICADA_STORE`, `CICADA_LISTEN`, …). A bad one is exit code 2 and names the variable
(1 for a token, which `App::tokens_with` reads only in `serve`); the operator commands read none of them.

| Variable | Meaning | Default |
| --- | --- | --- |
| `CICADA_FLOWS` | Flow type names, with commas, that `cicada.flow-runs` lists | none, and no projection |
| `CICADA_CONTAINER_PREFIX` | The start of the containers' names | `cicada-` |
| `CICADA_CONTAINER_IMAGES` | The images that may run, with commas, as `images()` takes them; `none` for no image | every image |
| `CICADA_OPERATOR_TOKEN`, `CICADA_WORKER_TOKEN` | The bearer token of each scope for `serve`, at least 32 characters | none |

- `dev` reads the first three: they name no store and open nothing. So a flow is listed in `dev` too.
- The tokens are given as they are, and the server gives their hashes to `App::tokens`: a user puts the same text in the
  worker's `CICADA_TOKEN`. A token that is too short, or the same for both, is refused at the start.
- A node that runs every image says so in one log line at its start, with the variable that limits it.

**Two small changes in `cicada-app`.** `App::auth_help(text)`: what `serve` says when it has no auth, in place of the
sentence on `App::tokens` and `App::host_auth`, which means nothing to a user without Rust. The help of `--listen` and
`--no-auth` no longer names these methods.

**The image.** Debian slim, built as `sample-service/Dockerfile` and with its build caches, user `cicada` (10001), the
volume `/data`. `ENTRYPOINT ["cicada-server"]` and `CMD ["serve"]`, so `docker run cicada-server get actors` works too.
It sets `CICADA_STORE=/data/cicada.db`, `CICADA_LISTEN=0.0.0.0:8080` and a grace period of 3 s. Without a token or
`CICADA_NO_AUTH=true` it refuses to start. The health check is `cicada-server health`, so the image needs no `curl`.

**The compose files.** `compose.yml` publishes `127.0.0.1:${CICADA_PORT:-8080}` only, and runs with `CICADA_NO_AUTH=true`
unless you set it to `false` with a token. `compose.docker.yml` adds the Docker socket and runs the node as root: the
socket's group differs per machine (0 on some, 991 on this Colima), and who has the socket is root on the machine
anyway. It is a file of its own, so nobody gives the socket away without knowing.

**On the wire and in the store.** Nothing new: 13 existing contracts are registered at the start. No ADR.

**What breaks.** Nothing for users. `docs/reference/cli.md` changes with the two help texts.

**The gate.** `dependency-trees.sh`: the crate is no library, so it stays out of the list that may not build
`cicada-containers`, as the sample is; a check of its own: its tree holds both SQL drivers, `bollard` and `ratatui`, and
no `cicada-sandbox`, `cicada-examples` or `cicada-test`. `feature-builds.sh` gets `cargo check -p cicada-server`, which
finds a feature that only the workspace turned on.

**Tests and docs.** `tests/server.rs` starts the binary: `dev` in an empty folder with a worker in another process (the
test binary starts itself, hosting `cicada_conformance::app`, as cargo gives no path to another crate's binary); the
flow by name through `get rows`; `serve` with tokens and without. The E2E class is `StockServerDockerTest`, on the two
compose files as shipped: SQLite, a container by `Containers::run` over HTTP, a stop with exit code 0, then PostgreSQL.
A second generated file, `docs/reference/server.md`, has the help of the binary and its node commands, checked by a test
of the crate and rewritten by `CICADA_UPDATE_CLI=true`. The guide is `docs/guide/server.md`.

**Not taken.**

- Finding the flows by themselves: a projection names its sources when the node is built, so the core would change.
- A settings file: one more thing to learn for four values.
- Token hashes, or several tokens per scope: a user would compute a hash first; who needs that writes a binary.
- No image by default in `serve`: the first container of every user would fail. The socket is the switch in the image.
- Creating `cicada.dead-letters/_` with a watch at the start: every failure would cost a message nobody asked for.
- `dev` as the image's command: a deployed image would serve without auth.
- A static build on Alpine: a third cold build in the gate, where Debian reuses the sample's.

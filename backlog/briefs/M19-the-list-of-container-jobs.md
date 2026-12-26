# M19 — See container jobs over HTTP

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: containers.md: Shared parts, GET /containers and GET /containers/{type}/{key}, Decisions.

## Problem

A container job is only an actor with a raw state, and its environment is in it. There is no list of jobs that says
what failed and how long it took.

## Change

- Optional `name`, `startedAt` and `endedAt` in the state of a job; its contract version goes up.
- The projection `cicada.container-jobs`, which finds its types by contract, and `GET /containers` and
  `/containers/{type}/{key}`. The request is not shown.
- `ContainerRoutes`, with the feature `http` of `cicada-containers`, given to `App::routes`. In
  `crates/cicada/Cargo.toml` the features `app` and `axum` also turn on `cicada-containers?/http`,
  `scripts/ci/feature-builds.sh` builds the feature alone, and the test in `crates/cicada` that writes
  `docs/openapi.json` merges these routes too.
- `AgentRuns` gives its two container types to `ContainerRoutes` by one call, with their own store.
- The bodies are in `cicada-core/src/api/containers.rs`, as those of flows are in `api/flows.rs`, and the calls in
  `cicada-client`. `cicada-app`, `cicada-client` and `cicada-axum` may not depend on `cicada-containers`, not even for
  tests (`scripts/ci/dependency-trees.sh`): test the commands and the client against the real routes in the tests of
  `cicada-containers` or `cicada-server`.
- The stock server has the list and the routes. `cicada get containers`, `cicada get container`, and
  `cicada.containers.list` and `.get`. An ADR.

Operations, as `openapi.json` of the design has them (`operationId`): `listContainers`, `getContainer`.

## Done when

- [x] Tests over HTTP: jobs of two types with each filter, the order and pages; a type that only a worker over HTTP
      hosts is in the list and can be read.
- [x] A test: the environment of a job is in no answer of these routes.
- [x] A test: a job saved by the version before has no times and is listed.
- [x] A running container whose state did not change writes no row and sends no hint.
- [x] The served document, `docs/openapi.json` and the TypeScript wire types hold the change, and their drift tests
      pass.
- [x] `docs/guide/containers.md` and `docs/guide/typescript.md` say it, with an example.

## Check

```sh
cargo test -p cicada-containers --all-features
cargo test -p cicada-client --all-features
cargo test -p cicada-server
cargo test -p cicada-app --all-features
CICADA_UPDATE_CLI=true cargo test -p cicada-app --features tui
CICADA_UPDATE_CLI=true cargo test -p cicada-server
bash scripts/ci/dependency-trees.sh
cargo check -p cicada-containers --features http
cargo check -p cicada --features app,docker
cargo test -p cicada-agents
CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features   # writes docs/openapi.json, before npm run gen
cargo test -p cicada --all-features
(cd typescript && npm run gen && npm run check && npm test)
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

Logs: M20. Files: M21. Orphans, `/agent-runs` and `/agent-types`: held.

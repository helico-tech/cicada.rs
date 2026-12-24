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

- [ ] A test: `cicada-server dev` starts in an empty folder; a worker of another process registers a type over HTTP
      and its actors run (the conformance worker, `cicada-conformance-app worker --server …`, will do).
- [ ] A test: a flow registered by name shows in `get rows cicada.flow-runs`.
- [ ] An E2E class builds the image, starts it and runs a container job through it. Name the class.
- [ ] `docs/reference/cli.md` covers the binary, or a second generated file does, checked for drift.
- [ ] `docs/guide/app.md` or a new `docs/guide/server.md` says what the stock server is, when to write your own
      binary, and how to run the image. `AGENTS.md` has its row in the map.

## Check

```sh
cargo test -p cicada-server --all-features
bash scripts/ci/dependency-trees.sh
CICADA_E2E=1 CICADA_E2E_ONLY=<the class> cargo test -p cicada-e2e -- --nocapture
```

## Out of scope

Publishing the image to a registry: the owner's step.

# K05 — One dependency line

Source: developer-experience review, 2026-12-24. This task needs a design first. It touches every crate, so it is
built alone.

## Problem

An application lists five or six crates from this repository, each as a git dependency with the same tag, plus
`serde` and `schemars` in versions that fit:

```toml
cicada = { git = "…", tag = "v0.40.2", features = ["sqlite"] }
cicada-app = { git = "…", tag = "v0.40.2", features = ["sqlite"] }
cicada-actors = { git = "…", tag = "v0.40.2" }
cicada-containers = { git = "…", tag = "v0.40.2", features = ["docker"] }
cicada-test = { git = "…", tag = "v0.40.2" }
serde = { version = "1", features = ["derive"] }
schemars = "1"
```

## Change

One line, with features for the parts:

```toml
cicada = { git = "…", tag = "v0.41.0", features = ["app", "sqlite", "actors", "containers", "docker"] }
```

```rust
use cicada::prelude::*;
use cicada::{actors::flow::Flow, app::App, containers::Run};
```

- `cicada` becomes the crate a user depends on. It re-exports the core at its root, as today, and the other crates
  as modules behind features: `app`, `actors`, `containers`, `client`, `axum`, `agents`, `test`, with `sqlite`,
  `postgres` and `docker` passed on.
- It re-exports `serde` and `schemars`, so that with the macros of K04 a user lists neither.
- One way to keep the change small: rename the core's package to `cicada-core`, and keep the dependency key
  `cicada` inside the workspace with `package = "cicada-core"`, so that the code of the other crates does not
  change. The design decides.
- The old way, one line per crate, keeps working.
- The consumer skill finds the source of a project's `cicada` through its lockfile
  (`skills/cicada/scripts/cicada_source.py`): it must still find it, for a project on the old layout and on the new.

- Take along, found in the review of S01, as this task changes `cicada-server` anyway: a token that is not ASCII passes
  the start of `cicada-server` and then every request with it gets a 401 (`crates/cicada-server/src/settings.rs`,
  `tokens`): refuse it at the start. `docs/guide/server.md` does not say that a container that runs `worker` needs
  `--no-healthcheck`, nor that a flow taken out of `CICADA_FLOWS` keeps its rows.

- From the review of K07: `docs/architecture.md` says `OpError::Invalid` in two places (near lines 284 and 1266) for a
  refusal of any call; a typed call gives `ActorApiError::Invalid`. The rustdoc of `ActorSystem::send` has a line of 142
  columns.

## Done when

- [ ] A test project with only the one line builds an app with an actor, a flow and a container job, on SQLite.
- [ ] A test project with the old lines still builds.
- [ ] `cargo test -p cicada-examples --test skill` passes, with a case for each layout in the resolver's tests.
- [ ] The gate's checks of features and dependency trees pass: `bash scripts/ci/feature-builds.sh` and
      `bash scripts/ci/dependency-trees.sh`.
- [ ] `README.md`, `docs/how-to/install.md`, `docs/how-to/upgrading.md` and the guides use the one line; the
      upgrade guide says how to move.
- [ ] The whole workspace builds and its tests pass.

## Check

```sh
cargo test --workspace
bash scripts/ci/feature-builds.sh && bash scripts/ci/dependency-trees.sh
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

Publishing to crates.io.

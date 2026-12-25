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

- [x] A test project with only the one line builds an app with an actor, a flow and a container job, on SQLite.
- [x] A test project with the old lines still builds.
- [x] `cargo test -p cicada-examples --test skill` passes, with a case for each layout in the resolver's tests.
- [x] The gate's checks of features and dependency trees pass: `bash scripts/ci/feature-builds.sh` and
      `bash scripts/ci/dependency-trees.sh`.
- [x] `README.md`, `docs/how-to/install.md`, `docs/how-to/upgrading.md` and the guides use the one line; the
      upgrade guide says how to move.
- [x] The whole workspace builds and its tests pass.

## Check

```sh
cargo test --workspace
bash scripts/ci/feature-builds.sh && bash scripts/ci/dependency-trees.sh
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

Publishing to crates.io.

## Design

### What a user writes

```toml
[dependencies]
cicada = { git = "…", tag = "v0.41.0", features = ["app", "sqlite", "actors", "docker"] }

[dev-dependencies]   # for tests on virtual time
cicada = { git = "…", tag = "v0.41.0", features = ["test"] }
tokio = { version = "1", features = ["macros", "rt", "test-util"] }
```

```rust
use cicada::actors::{Flow, FlowActor, Step};
use cicada::containers::{ContainerActor, ContainerSettings, ContainerSteps, DockerRuntime, Run};
use cicada::{app::App, prelude::*};

#[cicada::state]
struct Order { image: String }

struct Build;
impl Flow for Build {
    const TYPE: &'static str = "build";
    type Input = Order;
    type Output = i64;
    async fn run(&self, step: &mut Step, order: Order) -> Result<i64, HandlerError> {
        let end = step.container("build", Run::image(order.image).cmd(["true"])).await?;
        Ok(end.code.unwrap_or(-1))
    }
}
// main: App::new().host(CounterActor).host(FlowActor::new(Build)).host(ContainerActor::generic(..)).run()
```

### Crates

- The core moves to `crates/cicada-core`: package `cicada-core`, lib `cicada_core`. Inside the workspace the key `cicada`
  stays, with `package = "cicada-core"`, so no source of the other crates changes.
- `crates/cicada` is a new, thin crate without code of its own: `pub use cicada_core::*;` and one module per part with a
  glob of its crate. (Built so: with `pub use cicada_actors as actors` the compiler names `cicada::cicada_actors::Flow`.)
  No library crate depends on it. Its folder keeps the name, so older copies of the consumer skill, which look for
  `crates/cicada/Cargo.toml`, find new releases too.
- The core's own tests and doctests keep `use cicada::…` through a dev-dependency on the new crate. A prototype showed
  that this works, and that a package cannot depend on itself under another name.

| Feature | Gives | Also turns on |
| --- | --- | --- |
| `macros` (default), `sqlite`, `postgres`, `testing` | as today | the stores also in `app`, when it is on |
| `app`; `tui` | `cicada::app`; its terminal UI | the flow routes of `actors`, when it is on; `tui`: `app` |
| `actors` | `cicada::actors` | |
| `containers`; `docker`, `objects`, `objects-aws`, `objects-azure` | `cicada::containers` | `actors`; the last four: `containers` |
| `agents` | `cicada::agents` | `containers` |
| `client`, `otel` | `cicada::client`, `cicada::otel` | |
| `axum` | `cicada::axum`, which is `cicada-axum` | the flow routes of `actors`, when it is on |
| `test` | `cicada::test`, which is `cicada-test` | `testing`; `FakeRuntime`, when `containers` is on |

- `cicada::serde` and `cicada::schemars` are public, at the core's root. They replace the hidden `cicada::__private`,
  which the macros name today. A derive by hand needs `#[serde(crate = "cicada::serde")]`, or the crate's own line.
- `otel` is not in the list above. It is one line, and without it a user of telemetry is back at two.
- Own lines stay for what a program calls itself: `tokio` in tests and an async main, `axum` for own routes, `serde_json`.

### Checks

- Two small workspace members, `examples/one-line` and `examples/crate-per-line`: the same program with a counter, a flow
  and the container job, on the new and the old lines. A package sees only its own dependencies, so a missing re-export
  does not compile. A test starts `one-line` with `dev` on port 0, sends to the counter and runs a flow, without Docker.
- `feature-builds.sh` builds the core as today, the new crate with each feature alone, and both programs alone, without
  the features that the rest of the workspace turns on. `dependency-trees.sh`: without features the new crate builds no
  Cicada crate but the core and the macros; its container feature is the exception to ADR 0056.
- The resolver gets `cicada-core` in its list and a test for each layout; a project on two tags is still `mixed`.
- `examples/` depends on the one line, so the README, the guides and the worked examples say `cicada::app::App`.
  `sample-service`, `e2e` and `cicada-server` stay on the single crates.
- ADR 0123 (or the next free number) has the layout and what it changes in ADR 0056 and ADR 0120.

### What is stored or sent

Nothing changes: no wire format, contract, hash or schema. The turn log keeps its target `cicada::turns`.

### What breaks

- The old lines keep working, with nothing to edit; the lockfile gains `cicada-core`.
- Log targets of the core's modules are `cicada_core::…`. `RUST_LOG=cicada=debug` still matches, as it is a prefix;
  `cicada::runtime=debug` becomes `cicada_core::runtime=debug`.
- A `[patch]` of the crate `cicada` alone no longer replaces the core: patch `cicada-core` too.
- Contributors write `cargo test -p cicada-core` for the core's tests.

### Not taken

- The lib of `cicada-core` also named `cicada`, which keeps the log targets: `cargo doc --workspace` then fails on two libs
  of one name, seen in the prototype.
- The core stays in `crates/cicada` and the new crate gets another folder: less to move, but folder and package differ.
- Another name for the new crate: the line in every project would change.
- Merging the crates into one: every user would build all of it as one unit, and the crate checks would go.
- A feature `full`, or parts on by default: Docker and HTTP libraries in a build that did not ask for them.
- Re-exports of `tokio`, `axum` and `serde_json`: their attributes and versions are the program's own choice.
- Test projects outside the workspace: a second lockfile to keep up to date, and a download in the gate.

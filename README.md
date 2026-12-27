# Cicada for Rust

Cicada runs durable actors and flows inside your Rust program. An actor has a stored state and a mailbox, and each
message is one turn that commits the state, the messages it sends and its outcome together. A flow is ordinary async
code whose steps, sleeps and containers go on where they were after a crash or a restart.

## Quick start

One dependency line, in the `Cargo.toml` of a project of your own (`cargo new quickstart`) with
[access to this repository](docs/how-to/install.md#authenticate-cargo):

```toml
[dependencies]
cicada = { git = "https://github.com/helico-tech/cicada.rs", tag = "v0.42.0", features = ["app", "sqlite", "actors", "docker"] }
```

and this in `src/main.rs`: an actor, a flow of a step, a message, a sleep and a container, and a `main` that hosts them.

```rust,no_run
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use cicada::actors::{Flow, FlowActor, FlowRuns, Step};
use cicada::app::App;
use cicada::containers::{ContainerActor, ContainerSettings, ContainerSteps, DockerRuntime, Run};
use cicada::prelude::*;

#[cicada::actor_ref(type = "greeter", message = GreeterMsg)]
struct Greeter {
    id: String,
}

#[cicada::message]
enum GreeterMsg {
    Greet { name: String },
}

#[cicada::state]
#[derive(Default)]
struct GreeterState {
    #[serde(default)]
    greeted: u64,
    #[serde(default)]
    last: Option<String>,
}

struct GreeterActor;

impl Actor for GreeterActor {
    type Ref = Greeter;
    type State = GreeterState;

    fn create_on_send() -> Option<GreeterState> {
        Some(GreeterState::default())
    }

    async fn handle(&self, turn: &mut Turn<Self>, message: GreeterMsg) -> HandlerResult {
        match message {
            GreeterMsg::Greet { name } => {
                turn.state_mut().greeted += 1;
                turn.state_mut().last = Some(name);
            }
        }
        Ok(())
    }
}

/// Who to welcome.
#[cicada::state]
#[derive(Clone)]
struct Guest {
    name: String,
}

/// A welcome: a greeting, a message to the greeter, a sleep and a container that shouts the greeting.
#[derive(Default)]
struct Welcome {
    /// The first call of the greeting fails, as a service that is down for a moment.
    failed_once: AtomicBool,
}

impl Flow for Welcome {
    const TYPE: &'static str = "welcome";
    type Input = Guest;
    type Output = String;

    fn retry() -> RetryPolicy {
        RetryPolicy::fixed(3, Duration::from_secs(1))
    }

    async fn run(&self, step: &mut Step, guest: Guest) -> Result<String, HandlerError> {
        let greeting: String = step
            .run("greeting", |_key| async {
                if !self.failed_once.swap(true, Ordering::SeqCst) {
                    return Err("the greeting service is down".to_owned());
                }
                Ok(format!("Welcome, {}!", guest.name))
            })
            .await?;
        step.send("greet", &Greeter { id: "all".into() }, GreeterMsg::Greet { name: guest.name }).await?;
        step.sleep("pause", Duration::from_secs(2)).await?;
        let script = r#"echo "$GREETING" | tr a-z A-Z"#;
        let shout = Run::image("busybox:1.37.0").env("GREETING", &greeting).cmd(["sh", "-c", script]);
        let end = step.container("shout", shout).await?;
        Ok(end.into_success()?.logs.trim().to_owned())
    }
}

fn main() -> std::process::ExitCode {
    let settings = ContainerSettings::new("quickstart-").expect("a valid prefix");
    App::new()
        .host(GreeterActor)
        .host(FlowActor::new(Welcome::default()))
        .host(ContainerActor::generic(DockerRuntime::new(), settings))
        .project(FlowRuns)
        .routes(cicada::actors::flow_routes)
        .run()
}
```

Start a node. `dev` is a node for one developer: on `127.0.0.1:8080`, with its store in `./.cicada/dev.db` and without
tokens. It keeps its terminal:

```sh
cargo run -- dev
```

In another terminal, send to the actor, and start a flow (its container step needs Docker):

```sh
cargo run -- send greeter/all --type Greet --payload '{"name":"Ann"}' --wait
cargo run -- run welcome/ann --input '{"name":"Ann"}' --wait
```

The run prints `"WELCOME, ANN!"` after a few seconds. Its first step fails once and is tried again, it sleeps for two
seconds, and a container shouts the greeting in capitals. The
[tutorial](docs/tutorial.md) goes through this program in ten minutes, with the output of every command, and ends with
tests on virtual time.

## What Cicada guarantees

Each actor handles one message at a time. If a node dies, an
[eligible executor](docs/guide/core.md#pin-an-actor-to-an-executor) can run the turn again.
**External calls can happen more than once**: use the message id as their idempotency key. Nodes coordinate through the
shared store, PostgreSQL or SQLite; actors occupy memory only during a turn.

## Run the sample

From this checkout, without a project of your own:

```sh
cargo run -p cicada-sample-service -- dev
```

In another terminal, create a counter and send it a message:

```sh
cargo run -p cicada-app -- send e2e.counter/demo --type Step --payload '{"seq":1}' --create --wait
cargo run -p cicada-app -- get actor e2e.counter/demo -o json
```

The state’s `count` is 1 once the send prints `done`. To run a node anywhere else, use `serve`, with
tokens from [`App::tokens`](docs/guide/app.md#authentication).

Inspect actors and their mailboxes with the [terminal UI](docs/guide/app.md#command-line-and-terminal-ui):

![Cicada terminal UI: actor state and pending mailbox messages](docs/assets/tui.png)

## TypeScript

A service or script in TypeScript uses the same nodes over HTTP, and can host actors and durable flows of its own. This
flow makes a greeting, tells an actor, sleeps, waits for a signal and runs a container; a run goes on where it was after
a crash or a restart:

```ts
const welcome = defineFlow({
  type: "quickstart.welcome",
  input: t.object({ name: t.string() }),
  output: t.object({ greeting: t.string(), approvedBy: t.string() }),
  signals: { approval: t.object({ by: t.string() }) },
  async run(step, { name }) {
    const greeting = await step.run("greeting", () => `Welcome, ${name}!`);
    await step.send("greet", greeter.ref("all"), "Greet", { name });
    await step.sleep("pause", "2s");
    const approval = await step.signal("approval", t.object({ by: t.string() }), { timeout: "1m" });
    if (!approval) throw new PermanentFailure("nobody approved in time");
    const end = await step.container("shout", { image: "busybox:1.37.0", cmd: ["echo", greeting], timeout: "2m" });
    if (!succeeded(end)) throw new PermanentFailure(`the container failed: ${end.reason}`);
    return { greeting: end.logs.trim(), approvedBy: approval.by };
  },
});
```

[The quickstart](typescript/examples/quickstart/README.md) runs it in three commands against `cicada-server dev`, and
[the TypeScript guide](docs/guide/typescript.md) has the rest.

## Documentation

[Start here](docs/README.md) for the reading paths. Each guide starts with the task it helps you complete.
Use [Design with actors](docs/guide/design.md) to choose actors, ownership and protocols before writing handlers.

## Layers

`cicada` is the one crate your project depends on. The core is at its root; a feature turns on each other part, as a
module:

| You need | Use | Read |
| --- | --- | --- |
| Actor types, turns, stores and tests | `cicada`, with `sqlite` or `postgres`; `test` in dev-dependencies | [Core](docs/guide/core.md) |
| An HTTP API or typed client | `axum`, `client` | [HTTP](docs/guide/http.md) |
| A binary with dev, serve, worker and operator commands | `app` | [App](docs/guide/app.md) |
| A node without writing Rust, as a binary or an image | The binary `cicada-server` | [The stock server](docs/guide/server.md) |
| A client, actors or flows in TypeScript | The npm package `@helico-tech/cicada` | [TypeScript](docs/guide/typescript.md) |
| Supervision, scheduling, flows, permit pools, job graphs and message processing | `actors` | [Ready-made actors](docs/guide/actors.md) |
| Containers run from an application (optional) | `containers`, `docker` | [Containers](docs/guide/containers.md) |
| Agents run in containers: the spec, its check and the run (optional) | `agents` | [Agents](docs/guide/agents.md) |
| Traces and metrics | `otel` | [Telemetry](docs/guide/core.md#opentelemetry) |

## Using a release in another project

Cicada is a private Git dependency, one line as in the [quick start](#quick-start). With a flow and containers on
Docker:

```toml
cicada = { git = "https://github.com/helico-tech/cicada.rs", tag = "v0.42.0", features = ["app", "sqlite", "actors", "docker"] }
```

[Installation](docs/how-to/install.md) lists the features and covers repository access, workspaces and CI.
[`examples/one-line`](examples/one-line/src/main.rs) is a whole program on this line.
Read the [changelog](CHANGELOG.md) and [upgrade procedure](docs/how-to/upgrading.md) when changing tags.

## Building and testing

Use Rust 1.94 or newer:

```sh
cargo build --workspace
cargo test --workspace
```

[AGENTS.md](AGENTS.md) has the contributor rules and commands, including optional PostgreSQL and Docker tests.
For agents using Cicada in another project, [install the consumer skill](docs/how-to/install.md#install-the-coding-agent-skill)
or start with the [agent reading map](docs/agents.md).

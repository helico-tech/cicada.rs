# Cicada for Rust

Durable actors backed by PostgreSQL or SQLite. Each actor has a stored state and a mailbox. Cicada handles one
message at a time and commits its state, outgoing messages and outcome in one transaction.

If a node dies, an [eligible executor](docs/guide/core.md#pin-an-actor-to-an-executor) can run the turn again.
**External calls can happen more than once**: use the message id as their idempotency key. Nodes coordinate through the shared store; actors occupy memory only during a turn.

## Quick start

In a project of your own (`cargo new counter`), with
[access to this repository](docs/how-to/install.md#authenticate-cargo), put this in `Cargo.toml`:

```toml
[dependencies]
cicada = { git = "https://github.com/helico-tech/cicada.rs", tag = "v0.41.0", features = ["app", "sqlite"] }
```

and this in `src/main.rs`:

```rust,no_run
use cicada::prelude::*;

#[cicada::actor_ref(type = "counter", message = CounterMsg)]
struct Counter {
    id: String,
}

#[cicada::message]
enum CounterMsg {
    Add { amount: i64 },
}

#[cicada::state]
struct CounterState {
    #[serde(default)]
    total: i64,
}

struct CounterActor;

impl Actor for CounterActor {
    type Ref = Counter;
    type State = CounterState;

    async fn handle(&self, turn: &mut Turn<Self>, message: CounterMsg) -> HandlerResult {
        match message {
            CounterMsg::Add { amount } => turn.state_mut().total += amount,
        }
        Ok(())
    }
}

fn main() -> std::process::ExitCode {
    cicada::app::App::new().host(CounterActor).run()
}
```

Start a node, and from another terminal create a counter, send it a message and read it:

```sh
cargo run -- dev
# In another terminal:
cargo run -- send counter/a --type Add --payload '{"amount":5}' --create --wait
cargo run -- get actor counter/a -o json
```

The state's `total` is 5 once the send prints `done`. `dev` starts a node for one developer: on `127.0.0.1:8080`, with
its store in `./.cicada/dev.db` and without tokens. The [core guide](docs/guide/core.md#define-an-actor-type) explains
the parts and goes on from here.

### Run the sample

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
cicada = { git = "https://github.com/helico-tech/cicada.rs", tag = "v0.41.0", features = ["app", "sqlite", "actors", "docker"] }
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

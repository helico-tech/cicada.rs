# Tutorial: an actor and a flow in ten minutes

You write one Rust program, start a node with it and drive it from the command line. It has an actor, a flow that
sleeps and fails once and goes on, and a container step. At the end you test it on virtual time, with no waiting.

You need Rust 1.94 or newer, [access to this repository](how-to/install.md#authenticate-cargo) for Cargo, and, from
step 6, Docker. Every command below was run as it is shown. Message ids, times and the path of the store differ on your
machine.

## 1. Create the project

```sh
cargo new quickstart
cd quickstart
```

Add one line to `[dependencies]` in `Cargo.toml`. It names a release, and turns on the command line, SQLite, the ready-made
actors (the flow engine) and Docker:

```toml
cicada = { git = "https://github.com/helico-tech/cicada.rs", tag = "v0.42.0", features = ["app", "sqlite", "actors", "docker"] }
```

## 2. An actor

An actor has a ref, which is its address, a message type, a state type and a handler. Put this in `src/main.rs`:

```rust,no_run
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
            GreeterMsg::Greet { .. } => turn.state_mut().greeted += 1,
        }
        Ok(())
    }
}

fn main() -> std::process::ExitCode {
    cicada::app::App::new().host(GreeterActor).run()
}
```

- `Greeter` is the ref. Its one field is the key: `greeter/all` is the actor with the key `all`.
- `GreeterMsg` is what you can send it, and `GreeterState` is what it keeps. Cicada stores the state after each message,
  in the same transaction as everything else the handler did.
- `create_on_send` creates the actor with an empty state when its first message arrives.
- `main` hosts the actor in an `App`, which brings the command line.

## 3. Start a node and send to the actor

Start the node. The first build takes a minute or two:

```console
$ cargo run -- dev
2026-12-25T15:05:27.141532Z  INFO cicada_core::runtime::system: Actors node node-8b34362c started; hosting ["greeter"]
Listening on http://127.0.0.1:8080
Store: /home/you/quickstart/.cicada/dev.db
Types: greeter
Dev mode, not for production: no tokens, and a changed contract replaces the stored one
2026-12-25T15:05:27.141651Z  INFO cicada_app::node: Serving the HTTP API on 127.0.0.1:8080
```

`dev` is a node for one developer: its store is a SQLite file in `.cicada/`, it asks for no token, and it stays up until
you press Ctrl-C. In a second terminal, in the same folder, send a message and wait for its turn:

```console
$ cargo run -- send greeter/all --type Greet --payload '{"name":"Ann"}' --wait
message 20aa6e1d-6cea-4dd6-8a70-2a6301d2ba61 sent, due 2026-12-25T15:05:36.068014Z
message 20aa6e1d-6cea-4dd6-8a70-2a6301d2ba61 done
```

Read the actor's state:

```console
$ cargo run -- get actor greeter/all -o json
{
  "address": "greeter/all",
  "type": "greeter",
  "state": {
    "greeted": 1
  },
  "version": 1,
  "createdAt": "2026-12-25T15:05:36.068014Z",
  "paused": false,
  "parent": null,
  "pinnedTo": null,
  "labels": {},
  "lastTurnAt": "2026-12-25T15:05:36.070030Z"
}
```

The commands in the second terminal are the same binary: they find the node on this machine by themselves.

## 4. Change the state

Stop the node with Ctrl-C. Make the greeter remember who it greeted last. Two changes to `src/main.rs`:

```diff
 struct GreeterState {
     #[serde(default)]
     greeted: u64,
+    #[serde(default)]
+    last: Option<String>,
 }
```

```diff
         match message {
-            GreeterMsg::Greet { .. } => turn.state_mut().greeted += 1,
+            GreeterMsg::Greet { name } => {
+                turn.state_mut().greeted += 1;
+                turn.state_mut().last = Some(name);
+            }
         }
```

Start the node again, with `cargo run -- dev`. It takes the new state type, and says so:

```text
WARN cicada_core::runtime::system: Type greeter: the contract changed at version 1 and replaces the registered one (sha256:c89055… by sha256:096669…). A stored state or message that no longer fits it fails its turn; raise VERSION before a node with real data runs it
```

The warning is for you. `dev` replaces the stored contract of a type; `serve` refuses a changed one until you raise
the type's `VERSION`. The stored state of `greeter/all` has no `last`, and `#[serde(default)]` supplies it (an `Option`
is read as `None` when it is missing). A new field that is not an `Option` and has no default fails the next turn of an
actor that was stored without it: give it a default, or start with `cargo run -- dev --reset`, which deletes the
store. Send again:

```console
$ cargo run -- send greeter/all --type Greet --payload '{"name":"Bob"}' --wait
message 3dd3637f-506f-4085-b138-7c8af63831d5 sent, due 2026-12-25T15:05:51.153384Z
message 3dd3637f-506f-4085-b138-7c8af63831d5 done
$ cargo run -- get actor greeter/all -o json | head -8
{
  "address": "greeter/all",
  "type": "greeter",
  "state": {
    "greeted": 2,
    "last": "Bob"
  },
  "version": 2,
```

## 5. A flow

A flow is a job written as ordinary async code. Each `step` call saves its result before the flow goes on. A flow that
a crash or a restart interrupts replays from the top, takes the saved results and carries on at the first step that is
not saved. Replace `src/main.rs` with this program, which keeps the actor and adds the flow `welcome`:

```rust,no_run
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use cicada::actors::{Flow, FlowActor, FlowRuns, Step};
use cicada::app::App;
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
        Ok(greeting)
    }
}

fn main() -> std::process::ExitCode {
    App::new()
        .host(GreeterActor)
        .host(FlowActor::new(Welcome::default()))
        .project(FlowRuns)
        .routes(cicada::actors::flow_routes)
        .run()
}
```

- `Welcome` is the flow, hosted as the type `welcome`. A run is an actor too, `welcome/<key>`, with the input you give it.
- `step.run` calls your code and saves the result once. Anything that has an effect outside the program goes in
  one, because a step whose result is saved is never run again; the code itself may run again after a failure or a
  crash, as the note below says. The closure's error is not final: the flow's `retry` policy
  tries the step up to three times, a second apart. This one fails on purpose the first time it is called.
- `step.send` sends a message to an actor in the same transaction that saves the step. `step.sleep` saves the time to
  wake up. Nothing is held open while it sleeps.
- `FlowActor::new(Welcome::default())` hosts the flow. `flow_routes` adds the HTTP routes that `run` uses, and `FlowRuns`
  keeps the list of runs that `get runs` shows.

Stop the node, start it again and run the flow. `run` starts it, and `--wait` waits for its output:

```console
$ cargo run -- run welcome/ann --input '{"name":"Ann"}' --wait
run welcome/ann started
"Welcome, Ann!"
```

It takes about four seconds. In the terminal of the node, you can see the step fail and be tried again a second later:

```text
2026-12-25T15:06:26.853844Z  INFO cicada::turns: turn failed, retried: the greeting service is down actor="welcome/ann" msg="Continue" id="71a84870-a0aa-4c38-b619-0aed3a52f80d" retry="in PT1S"
```

Look at the run, and at what it saved:

```console
$ cargo run -- get run welcome/ann
RUN          STATUS  WAITING  RETRIES  STARTED  ENDED  FAILURE
welcome/ann  done    -        0        4s       1s     -
$ cargo run -- get actor welcome/ann -o json
{
  "address": "welcome/ann",
  "type": "welcome",
  "state": {
    "input": {
      "name": "Ann"
    },
    "journal": [
      {
        "kind": "step",
        "id": "greeting",
        "result": "Welcome, Ann!",
        "at": "2026-12-25T15:06:27.854287Z"
      },
      {
        "kind": "send",
        "id": "greet",
        "to": "greeter/all",
        "message": "309dcb75-5e3a-4799-9a6d-7bfa10fd1b63",
        "create": null,
        "reply": false,
        "at": "2026-12-25T15:06:27.856244Z"
      },
      {
        "kind": "sleep",
        "id": "pause",
        "until": "2026-12-25T15:06:29.858264Z",
        "at": "2026-12-25T15:06:27.858264Z"
      }
    ],
    "status": "done",
    "output": "Welcome, Ann!",
  …
```

The journal is the flow's memory: the step with its result, the message to the greeter and the sleep with the time it
ends.

**Stop the node in the middle of a run.** Start a run with a new key, without `--wait`, and stop the node with Ctrl-C
within two seconds, while the run sleeps:

```console
$ cargo run -- run welcome/dee --input '{"name":"Dee"}'
run welcome/dee started
```

Start the node again with `cargo run -- dev`. It picks the run up where it was. Ask a moment later, and again a few
seconds after:

```console
$ cargo run -- get run welcome/dee
RUN          STATUS   WAITING  RETRIES  STARTED  ENDED  FAILURE
welcome/dee  running  -        0        3s       -      -
$ cargo run -- get run welcome/dee
RUN          STATUS  WAITING  RETRIES  STARTED  ENDED  FAILURE
welcome/dee  done    -        0        7s       3s     -
$ cargo run -- get actor greeter/all -o json | head -8
{
  "address": "greeter/all",
  "type": "greeter",
  "state": {
    "greeted": 4,
    "last": "Dee"
  },
  "version": 4,
```

The run went on after the restart, and did not greet again: `greeted` was 3 from the two messages you sent and Ann's
run, and Dee adds one. A run that is `done` already when you look was too quick for your Ctrl-C: use another key and
try again.

**A step can run more than once.** If a node dies after the closure finished and before its result was saved, the
closure runs again. Give calls that matter the step's key, which the closure receives as `_key` and which is the same
on every attempt, as their idempotency key.

## 6. A container step

Add a step that runs a container, and host the container actor that runs it. Docker must be running. Three changes to
`src/main.rs`:

```diff
 use cicada::app::App;
+use cicada::containers::{ContainerActor, ContainerSettings, ContainerSteps, DockerRuntime, Run};
 use cicada::prelude::*;
```

```diff
         step.sleep("pause", Duration::from_secs(2)).await?;
-        Ok(greeting)
+        let script = r#"echo "$GREETING" | tr a-z A-Z"#;
+        let shout = Run::image("busybox:1.37.0").env("GREETING", &greeting).cmd(["sh", "-c", script]);
+        let end = step.container("shout", shout).await?;
+        Ok(end.into_success()?.logs.trim().to_owned())
     }
```

```diff
 fn main() -> std::process::ExitCode {
+    let settings = ContainerSettings::new("quickstart-").expect("a valid prefix");
     App::new()
         .host(GreeterActor)
         .host(FlowActor::new(Welcome::default()))
+        .host(ContainerActor::generic(DockerRuntime::new(), settings))
         .project(FlowRuns)
         .routes(cicada::actors::flow_routes)
```

`step.container` runs the image with a command, waits for it to end and returns its end, with its output in `logs`. A
container that exits with another code than 0 is returned as well, and its `success()` is false: the step itself does not
fail. `into_success()?` turns such an end into an error, which ends the run as `failed` with the container's reason,
`the container failed: exited with code 3; its log ends with: …`. Without it the flow goes on with a failed container,
so keep it unless the flow handles the end itself.
Stop the node, start it again and run a flow with a new key. The first run pulls the image, which takes a moment:

```console
$ cargo run -- run welcome/bob --input '{"name":"Bob"}' --wait
run welcome/bob started
"WELCOME, BOB!"
```

The whole program is [`examples/examples/quickstart.rs`](../examples/examples/quickstart.rs), and the code of the
[README](../README.md#quick-start). Run it from a checkout of this repository with
`cargo run -p cicada-examples --example quickstart -- dev`.

## 7. Test it on virtual time

A test runs the actors in memory, and the clock stands still until you move it: the retry, the sleep and the container
cost no real time. Add the test feature and `tokio` to `Cargo.toml`:

```toml
[dev-dependencies]
cicada = { git = "https://github.com/helico-tech/cicada.rs", tag = "v0.42.0", features = ["test"] }
tokio = { version = "1", features = ["macros", "rt", "test-util"] }
```

Add this to the end of `src/main.rs`. `FakeRuntime` stands in for Docker, and the test ends the container itself:

```rust
#[cfg(test)]
mod tests {
    use cicada::actors::{FlowOutcome, FlowRun};
    use cicada::containers::{ContainerRuntime, ContainerStatus, FakeRuntime, Label, PREFIX_LABEL};
    use cicada::test::TestActors;

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn the_greeter_counts_its_greetings() {
        let test = TestActors::builder().with(|node| node.host(GreeterActor)).build().await.unwrap();
        let all = Greeter { id: "all".into() };
        test.send(&all, GreeterMsg::Greet { name: "Ann".into() }).await;
        test.run_until_idle().await;
        let state = test.state::<_, GreeterState>(&all).await;
        assert_eq!((state.greeted, state.last.as_deref()), (1, Some("Ann")));
    }

    #[tokio::test(start_paused = true)]
    async fn a_welcome_retries_greets_sleeps_and_shouts() {
        let docker = FakeRuntime::new();
        let job = ContainerActor::generic(docker.clone(), ContainerSettings::new("job-").unwrap());
        let test = TestActors::builder()
            .with(|node| node.host(GreeterActor).host(FlowActor::new(Welcome::default())).host(job))
            .build()
            .await
            .unwrap();
        let run = FlowRun::<Welcome>::named("ann").start(test.system(), Guest { name: "Ann".into() }).await.unwrap();

        // The first greeting fails; a second later it is tried again, and then the run sleeps for two seconds.
        test.advance_time_by(Duration::from_secs(4)).await;
        let started = docker.list(&Label::new(PREFIX_LABEL, "job-")).await.unwrap();
        docker.set_logs(&started[0].name, "WELCOME, ANN!");
        docker.exit_with(&started[0].name, ContainerStatus::Exited { code: 0 });
        test.advance_time_by(Duration::from_secs(3)).await;

        let end = run.result(Duration::from_secs(1)).await.unwrap();
        assert!(matches!(end, FlowOutcome::FlowDone { ref output, .. } if output == "WELCOME, ANN!"), "{end:?}");
        let all = Greeter { id: "all".into() };
        assert_eq!(test.state::<_, GreeterState>(&all).await.last.as_deref(), Some("Ann"));
    }
}
```

`advance_time_by` moves the clock and runs what falls due on the way ([more on `TestActors`](guide/core.md#testing-with-testactors)). The first test sends one message. The second
starts the flow, lets the failed greeting be tried again and the sleep pass, and ends the fake container with its
output. Run them:

```console
$ cargo test
running 2 tests
test tests::the_greeter_counts_its_greetings ... ok
test tests::a_welcome_retries_greets_sleeps_and_shouts ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s
```

## Where to go next

| You want to | Read |
| --- | --- |
| Know what a turn guarantees, retries and the other parts of an actor | [Core](guide/core.md) |
| Run the node for real, with tokens, PostgreSQL and operator commands | [App](guide/app.md), [Operations](operations.md) |
| Write flows with signals, replies, cleanup and calls side by side | [Ready-made actors: flows](guide/actors.md#flows) |
| Run containers from actors, with volumes, networks and outputs | [Containers](guide/containers.md) |
| Choose actors, owners and protocols before you write | [Design with actors](guide/design.md) |
| Call a node from a service or serve it from your own axum router | [HTTP](guide/http.md) |
| Do all of this in TypeScript | [TypeScript](guide/typescript.md) |
| Run a node without Rust | [The stock server](guide/server.md) |
| Read finished examples with tests | [The examples](guide/core.md#examples) |

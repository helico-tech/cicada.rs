# C02 — Run a container in one call

Source: developer-experience review, 2026-12-24. This task needs a design first. It comes after C01 and F06.

## Problem

To run `alpine echo hello` from a flow, a host touches eleven types and writes six statements: a `ContainerJob`
with its `Request` and `spec` (`crates/cicada-containers/src/actor/mod.rs:101`, `:175`), `ContainerSpec::new`
(`src/spec.rs:95`, public fields and no builder), `ContainerActor::new` (`actor/mod.rs:624`),
`ContainerSettings::new` (`:528`), `DockerRuntime`, `Container::<J>::named` (`:454`), `ContainerState::new`
(`actor/wire.rs:478`), `Target::child` (`crates/cicada-actors/src/flow.rs:1377`), `ContainerMsg` (`wire.rs:28`) and
`ContainerEnd` (`wire.rs:233`); then `step.request(.., |reply| ContainerMsg::StartWithReply { reply })`,
`step.wait`, and `step.send(.., ContainerMsg::Remove)`. The guide's example is at `docs/guide/containers.md:654-673`.

## Change

As a user writes it (the design fixes the names):

```rust
// once, in main
App::new().host(ContainerActor::generic(DockerRuntime::new(), ContainerSettings::new("job-")?))

// in a flow
let end = step.container("scan", Run::image("alpine:3").cmd(["echo", "hello"])).await?;
println!("{}", end.exit_code);

// in host code, without a flow
let end = containers.run(Run::image("alpine:3").cmd(["echo", "hello"])).await?;
```

- **A builder for a run**: image, command, environment, working folder, limits, timeout, and what else
  `ContainerSpec` holds that a first user needs. `ContainerSpec` stays for the rest.
- **A ready-made job** whose request is that description, with a fixed type name, hosted in one line. Its contract
  is pinned in `docs/reference/contracts/` like those of the other ready-made actors.
- **`step.container(id, run)`**: creates the job's actor as a child of the run under a key made from the run and the
  step, starts it, waits for its end and returns it. The container is removed at its end (C01). When the run is
  cancelled while it waits, the container is stopped and removed.
- **Where it lives.** The pool steps are inherent methods inside `cicada-actors`
  (`crates/cicada-actors/src/flow/pools.rs:73`); another crate cannot add those. So this is a trait in
  `cicada-containers` over the public `Step`, behind a feature that brings `cicada-actors` in.
- **What may run.** The ready-made job runs whatever image its request names. Give it a setting that limits the
  images, open by default, and say in the guide what open means on a node that others can reach.

## Done when

- [x] A test with `FakeRuntime` on virtual time: the flow above gets the exit code, and afterwards no container is
      left.
- [x] A test: the run is cancelled while the container runs; the container is stopped and removed.
- [x] A test: the node restarts while the container runs; the flow still gets the end, and the container was
      started once.
- [x] A test: with the image setting closed, a request for another image is refused with a reason.
- [x] A test of `containers.run` from host code.
- [x] The job's contract file is in `docs/reference/contracts/`, checked like the others.
- [x] `docs/guide/containers.md` opens with the one-call form; the long form follows for the cases that need it.

## Check

```sh
cargo test -p cicada-containers --all-features
CICADA_UPDATE_CONTRACTS=true cargo test --workspace && git status --short
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs
```

## Out of scope

Inputs and outputs in the one-call form, beyond what the design finds cheap.

## Design

**What a user writes.**

```rust
use cicada_containers::{ContainerActor, ContainerSettings, ContainerSteps, Containers, DockerRuntime, Run};

// once, in main
let settings = ContainerSettings::new("job-")?;
App::new().host(ContainerActor::generic(DockerRuntime::new(), settings))
// or closed: .host(ContainerActor::generic(docker, settings).images(["alpine:3", "ghcr.io/acme/*"])?)

// in a flow; `end` is the ContainerEnd of the long form
let end = step.container("scan", Run::image("alpine:3").cmd(["echo", "hello"])).await?;
if end.success() { println!("{}", end.logs); } // `end.code` is Some(0)
let end = step.container("test", run).await?.into_success()?; // anything but exit 0 ends the flow, with the log's end

// in host code: a system, a client, or the `&*api` of an App hook
let containers = Containers::new(&system);
let end = containers.run(Run::image("alpine:3").cmd(["echo", "hello"])).await?;
let end = containers.run_as("report-2026-12-24", run).await?; // same key: the same container, so safe to repeat
```

**`Run`** has `image`, `entrypoint`, `cmd`, `env(name, value)`, `workdir`, `user`, `cpus(1.5)`, `memory_mib(512)` and
`timeout(Duration)`, which wins over the settings'. It is saved in the store, so it takes no secrets: the docs send
secrets, mounts, networks, inputs and outputs to a `ContainerJob` of your own.

**The end.** `step.container` is `Ok` for every end, as `Command::status` is: a non-zero exit, a refused image and a
timeout are data. New on `ContainerEnd`: `success()`, exited with 0, and `into_success()`, else a permanent
`HandlerError` with the reason and the last log lines.

**`step.container(id, run)`** is the trait `ContainerSteps` on `Step`. It saves the request `{id}` and the wait
`{id}:wait`; an id over 93 characters is an error before anything starts. The key is `<run key>-<id>-<8 random hex>`,
cleaned and cut to a valid name. Random, and saved with the request: a run deleted and started again under its old key
must not adopt the container of its former life.

**Cancel.** `on_cancel` is the user's code and empty by default, so the container is only stopped by itself if the flow
runner does it. This needs a small addition to `cicada-actors`, outside this task's `touches`:

- `Target::child(&job, &initial).on_cancel(ContainerMsg::Remove)` saves a message with the request.
- When the run is cancelled, or its main code fails, the runner's cleanup first sends it for each request without a
  reply (`{id}:cancel`), then waits for the reply (`{id}:wait`) unless a main wait on it timed out. Then it calls the
  user's `on_cancel`. So a `cancelled` run has no container still working. A long-form job gets this with the same call.

If Docker is down the wait lasts about 6 minutes, and longer when its calls hang: the job then ends after its 10 errors.
The container may still run then, and its actor keeps trying to remove it. Deleting a run still deletes
the job's actor at once and leaves its container to the `OrphanWatch`, as now.

**`containers.run`** creates an independent actor with a random key whose state has the goal `run`, sends it `Check`,
and reads its state until it holds the end (50 ms, doubling to 1 s). It needs no new message. It waits as long as the
container runs; reads that are `Unavailable` are tried again for a minute. Dropping the call leaves the container
running to its end. The actor stays with its end until it is deleted.

**`images`** takes exact names, or a start that ends in `:*` or `/*`; anything else with a `*` is an error. It compares
the text of the request, so `alpine` is not `alpine:3`. Another image ends `failed`, `notStarted`: ``the image `x:1` is
not one this node runs; it allows alpine:3, ghcr.io/acme/*``. It is checked when the container is created. The guide
says what open means: whoever may create actors on the node runs any program on its Docker machine.

**On the wire.** The type `cicada.container`, version 1, pinned in `docs/reference/contracts/`. Its request:

```json
{"image": "alpine:3", "cmd": ["echo", "hello"], "env": {"A": "1"}, "cpuMillis": 1500, "memoryBytes": 536870912,
 "timeout": "PT10M"}
```

`JournalEntry::Send` gets an optional `onCancel: {"type": "Remove", "payload": {}}`, within `FLOW_VERSION` 3,
which no release has had. `CONTAINER_VERSION` stays 0. ADR 0116 records both.

**What breaks.** A `match` or literal of `JournalEntry::Send` that names every field. The contract of every flow
changes, which 0.41.0 does already. No feature is needed: the crate depends on `cicada-actors` already.

**Not taken.**

- Only a helper for the user's `on_cancel`, `cleanup.remove_container("scan")`: stays within `cicada-containers`, but
  a flow that forgets it leaves the container running. The fallback if `cicada-actors` must not change now.
- The container's actor looks at its run at each poll: a turn cannot read another actor.
- An `Err` for a non-zero exit: loses the log and the code of the common case. `into_success` gives it in one word.
- `exit_code` in place of `code`: a rename in every container contract for little.
- `generic` over `Arc<dyn ContainerRuntime>` only: it takes `impl Into` of it, so `DockerRuntime::new()` fits as it is.
- Files, networks and volumes in `Run`: each opens more of the machine to a request. The long form has them.

**Changed with the go.** `ContainerEnd` is `#[must_use]`. `containers.run` should also delete its actor; `ActorCalls`
has no delete, so that is a task of its own, C04. `onCancel` is a `StoredMessage`, so its name field is `type`. The ADR
is 0116, as 0115 was taken.

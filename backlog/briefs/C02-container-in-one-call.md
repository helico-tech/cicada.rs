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

- [ ] A test with `FakeRuntime` on virtual time: the flow above gets the exit code, and afterwards no container is
      left.
- [ ] A test: the run is cancelled while the container runs; the container is stopped and removed.
- [ ] A test: the node restarts while the container runs; the flow still gets the end, and the container was
      started once.
- [ ] A test: with the image setting closed, a request for another image is refused with a reason.
- [ ] A test of `containers.run` from host code.
- [ ] The job's contract file is in `docs/reference/contracts/`, checked like the others.
- [ ] `docs/guide/containers.md` opens with the one-call form; the long form follows for the cases that need it.

## Check

```sh
cargo test -p cicada-containers --all-features
CICADA_UPDATE_CONTRACTS=true cargo test --workspace && git status --short
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs
```

## Out of scope

Inputs and outputs in the one-call form, beyond what the design finds cheap.

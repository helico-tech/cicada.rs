# Proposal

## Why

A container that holds a secret file (`secret_files`, ADR 0056 line) should never write a core dump. Upstream
`docker.service` sets `LimitCORE=infinity`, and the default core pattern writes into the working directory, which often
sits on a named volume: a crash would put the secret on disk, which secret files exist to prevent. Factory sets
`RLIMIT_CORE=0` inside its own agent binary, but its Git image and others run no process of Factory's (Factory issue
0091; asked 2026-11-30, additive, no hurry).

## What Changes

- `ContainerSpec::ulimits`: resource limits of the container, Docker's `HostConfig.Ulimits`, for example `core` with
  soft and hard limit 0. Applied by `DockerRuntime` at create, like `sysctls`; checked before anything is made.

To decide in the design: the type (a map from name to soft and hard limit, or a list); which names are accepted
(Docker's list, or any name passed through); what an invalid name or a soft limit above the hard one does
(`InvalidSpec` at create, as `sysctls`); the fake runtime's model; whether the docs recommend `core = 0` with
`secret_files`.

## Out of scope

- Setting a default ulimit for every container, or tying `core = 0` to `secret_files` automatically.
- Other `HostConfig` fields.

## Order

After `referee-in-gate` (archived).

## Impact

Crates: cicada-containers, cicada-e2e.

`crates/cicada-containers/src/spec.rs` (`#[non_exhaustive]`, so no break), `src/docker/map.rs` and `src/docker/mod.rs`,
`src/fake.rs`; a step in `e2e/tests/suite/container_docker.rs` that `ulimit -c` is 0, beside the sysctls step. No
contract change: the spec is built by a job, not sent. Docs handoff: the containers guide.

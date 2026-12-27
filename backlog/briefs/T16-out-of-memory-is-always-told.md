# T16 — A container that ran out of memory always says so

Source: the gate on `4d4b4c5b`, 2026-12-27: `ContainerDockerTest::out_of_memory_is_failed` failed with
`not failed: Exited { code: 137 }`.
Read first: `status_of` in `crates/cicada-containers/src/docker/map.rs`, `inspect`, `wait` and `list` of
`DockerRuntime`; `out_of_memory_is_failed` in `e2e/tests/suite/container_docker.rs`.

## Problem

Docker sets `OOMKilled` of a container a moment after it says that the container exited. Measured on 2026-12-27 with
Docker 29.5.2: 200 containers of `postgres:18` with 32 MB that ran `tail /dev/zero`, eight at a time, each inspected
until it no longer ran and again one second later. In 5 of them the first answer was `exited 137 false` and the second
`exited 137 true`. One at a time, 60 of 60 were right at once.

`DockerRuntime` takes the first answer, so on a busy machine a job that ran out of memory ends as `Exited` with code 137
in place of `Failed` with `out of memory`. The end is stored, so it stays wrong.

## Change

- An exit with code 137, a memory limit, no `OOMKilled` and no error may be such a one: look again for a short while
  before it is told as the end, and take `out of memory` as soon as Docker says it. An exit that is long past needs no
  second look: `FinishedAt` tells.
- Every way to the status gives the same answer: `inspect`, `wait`, `list` and what the container actor polls. A
  container that a user killed, by `stop` past its grace time or by hand, still ends as code 137, at most that short
  while later.
- No wait for a container without a memory limit, with another code, or in a list of many containers one by one.

## Done when

- [ ] Tests with a scripted Docker answer: first `false` and then `true` gives `out of memory`; always `false` gives
      code 137 after the short while; an old exit and one without a limit are told at once.
- [ ] The probe of the Problem, 200 containers eight at a time through `DockerRuntime`, gives `out of memory` each time;
      the report has the numbers. It need not become a test.
- [ ] A line in `CHANGELOG.md`.

## Check

```sh
cargo test -p cicada-containers --all-features
CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture
```

## Out of scope

A process of the container that ran out of memory while the container went on.

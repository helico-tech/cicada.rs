# Docs handoff for container-ulimits

Version: 0.29.2. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

- `cicada-containers`: `ContainerSpec::ulimits`, a `BTreeMap<String, Ulimit>` from a limit's name to its soft and hard
  limit, empty by default, so no container changes. `Ulimit` is a new public type (`#[non_exhaustive]`, fields
  `soft: i64` and `hard: i64`, made with `Ulimit::new(soft, hard)`); -1 means unlimited. Example:
  `spec.ulimits.insert("core".into(), Ulimit::new(0, 0));` (the unit tests of `spec.rs` and the E2E step).
- `DockerRuntime` passes them as Docker's `HostConfig.Ulimits`, one entry per name in name order, and sends none when
  the map is empty, so a spec without ulimits sends the same request as before (`docker/map.rs` tests).
- Both runtimes fail `create` with `InvalidSpec`, before anything is looked up or made, for a name outside Docker's
  list (`core`, `cpu`, `data`, `fsize`, `locks`, `memlock`, `msgqueue`, `nice`, `nofile`, `nproc`, `rss`, `rtprio`,
  `rttime`, `sigpending`, `stack`), a limit below -1, or a soft limit above the hard one (-1 counts as unlimited, so
  soft -1 with a finite hard limit is refused). Docker itself would accept those at create and fail only at start. The
  message names the ulimit, as `create <name>: ulimit "cores" is not one of Docker's ulimits`.
- A valid limit the host does not allow passes `create` and fails `start` with the runtime's error (kind `Other`): for
  example `nofile` unlimited (above the kernel's `fs.nr_open`) or, on rootless Docker, a hard limit above the daemon's
  own.
- The fake runtime refuses the same specs and keeps valid ulimits with the spec; it runs no processes they could limit.
- `Debug` of a spec shows the ulimits; they are not secret.
- Proved by the E2E step `ulimits_reach_the_container_a_refused_one_makes_nothing_and_one_the_host_refuses_fails_start`
  of `ContainerDockerTest`: `core = 0/0` makes `ulimit -c` and `ulimit -Hc` print `0`; `cores` and `nofile 4096/1024`
  make nothing; `nofile -1/-1` is created and fails `start`.

No guarantee row, contract, CLI or OpenAPI change (the OpenAPI document only carries the new version).

## 1. Ulimits in the runtime calls

**Where.** `docs/guide/containers.md`, `Runtime calls`: a paragraph after the one on `sysctls`.
**Text.** `ulimits` (from 0.29.2) sets resource limits of the container's processes, Docker's `--ulimit`: a map from a
limit's name to a `Ulimit::new(soft, hard)`, such as `spec.ulimits.insert("core".into(), Ulimit::new(0, 0))`; -1 means
unlimited. The names are Docker's: `core`, `cpu`, `data`, `fsize`, `locks`, `memlock`, `msgqueue`, `nice`, `nofile`,
`nproc`, `rss`, `rtprio`, `rttime`, `sigpending` and `stack`. Another name, a limit below -1 or a soft limit above the
hard one fails `create` with `InvalidSpec` before anything is made; Docker itself would fail only at start. Empty by
default: the container gets the daemon's limits. Limits are not secret: `Debug` shows them.
**Caveats.** A valid limit that the host does not allow still fails at start, with the runtime's error: `nofile`
unlimited is always above the kernel's `fs.nr_open`, and on rootless Docker a hard limit cannot exceed the daemon's
own. The check cannot know the host's limits.

## 2. No core dumps with secret files

**Where.** `docs/guide/containers.md`, `Secret files`: a sentence or a list item, for example after the paragraph that
starts `Why not copy_in`.
**Text.** Give a container with secret files the ulimit `core` with soft and hard limit 0
(`spec.ulimits.insert("core".into(), Ulimit::new(0, 0))`). Docker's daemon often runs with an unlimited core size
(`LimitCORE=infinity` in the upstream `docker.service`), and the default core pattern writes into the working
directory, which often sits on a named volume: a crash would then write the process's memory, the secrets included, to
disk.
**Caveats.** Not set automatically: `secret_files` does not change the ulimits, and no container gets a default ulimit.
A process inside can lower its limits but not raise the hard one.

## 3. The fake refuses the same ulimits

**Where.** `docs/guide/containers.md`, `Test with the fake`: the sentence `it refuses the same sysctls as the Docker
backend`.
**Text.** It refuses the same sysctls and ulimits as the Docker backend.

## Blocking

None.

## Status

Ran: `cargo test -p cicada-containers --all-features` (375 passed, 0 failed), the E2E class `ContainerDockerTest`
(42 passed, 0 failed), `cargo test -p cicada-examples --test docs` (11 passed), `--test skill` (18 passed) and `--doc`
(59 passed). All text above is proposed; no prose is written yet.

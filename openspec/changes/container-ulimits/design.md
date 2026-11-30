# Design

## Context

`ContainerSpec` (`#[non_exhaustive]`) is built by a job's `spec()`, never sent, so a new field changes no contract.
`sysctls` is the pattern: a `BTreeMap` on the spec, `check_sysctls` shared by `DockerRuntime::create` and the fake
runtime (`InvalidSpec` before anything is made), mapped to `HostConfig` in `docker/map.rs`, and an E2E step in
`e2e/tests/suite/container_docker.rs`. Docker's `HostConfig.Ulimits` is a list of `{Name, Soft, Hard}` with `i64`
limits; `-1` means unlimited.

## Decisions

1. **`pub ulimits: BTreeMap<String, Ulimit>`**, with `pub struct Ulimit { pub soft: i64, pub hard: i64 }`,
   `#[non_exhaustive]` with `Clone, Debug, PartialEq, Eq` like `Tmpfs` and `Mount`, and `Ulimit::new(soft, hard)`;
   empty by default, so no container changes. A map keeps names unique, as Docker needs.
   Example: `spec.ulimits.insert("core".into(), Ulimit::new(0, 0));`. Not taken: a list (duplicates to refuse), one
   field per limit (only `core` is asked for today; a map covers the rest without new API).
2. **Docker's names only**: `core`, `cpu`, `data`, `fsize`, `locks`, `memlock`, `msgqueue`, `nice`, `nofile`,
   `nproc`, `rss`, `rtprio`, `rttime`, `sigpending`, `stack`: the list of Docker's command line (go-units); the API
   itself passes any name to runc. `check_ulimits`, shared like `check_sysctls`, fails with `InvalidSpec` before
   anything is made for another name, a limit below `-1`, or a soft limit above the hard one (`-1` counts as
   unlimited). Reason: Docker accepts an unknown name and a soft limit above the hard one at create and fails only at
   start (`wrong rlimit value`, `invalid argument`), after the container exists; the early check fails clearly and
   lets the fake refuse the same specs. Not taken: passing any name through (late errors, and the fake could not
   match Docker).
3. **A limit the host refuses fails at start.** A valid limit that the kernel or the daemon does not allow, such as
   `nofile` unlimited (above `fs.nr_open`) or, on rootless Docker, a hard limit above the daemon's own, passes create
   and fails `start` with the runtime's error (kind `Other`), as a namespaced sysctl the kernel lacks does. The field
   doc and the guide say so; the check cannot know the host's limits.
4. **The mapping**: `HostConfig.ulimits` gets one entry per map entry in name order, `None` when the map is empty, so
   a spec without ulimits sends the same request as today.
5. **The fake runtime** checks the same and keeps nothing else; it runs no processes. Its doc, and the doc of
   `ContainerRuntime::create` (`src/runtime.rs`), name `ulimits` beside `sysctls`.
6. **No automatic `core = 0` for `secret_files`.** The proposal keeps defaults unchanged; the guide recommends
   `core = 0` with `secret_files` and says why (a core dump can write a secret to a volume).
7. **`Debug`** shows the ulimits; they are not secret.

## Tests

- `spec.rs`: each refusal (an unknown name, a limit of `-2`, soft above hard, `-1` soft with a finite hard) and a valid
  `core = 0`, `nofile = 1024/4096` and `core = -1/-1`.
- `docker/map.rs`: no ulimits, no list; two ulimits map in name order with their limits.
- `fake.rs`: an invalid ulimit fails `create` with `InvalidSpec` and makes nothing.
- E2E step in `container_docker.rs`, beside the sysctls step: a container with `core = 0` prints `0` for `ulimit -c`
  (and `ulimit -Hc`); one with an unknown name makes nothing; one with `nofile = -1/-1` is created and fails `start`
  (unlimited is always above Linux's `fs.nr_open`).

## Docs

Handoff only, nothing blocks: the containers guide's hardening part gains `ulimits`, with `core = 0` next to secret
files and the reason.

# C01 — Docker that cannot stop a start; containers removed at their end; a turn that survives a pull

Source: developer-experience review, 2026-12-24.

## 1. A host whose `main` builds the Docker runtime does not start without Docker

`DockerRuntime::connect() -> Result<Self, ContainerError>` (`crates/cicada-containers/src/docker/mod.rs:136`) does
not contact the daemon, but it fails with `DaemonUnavailable` when the socket file is missing (doc at `:127-134`). A
host writes `DockerRuntime::connect()?` in `main`, so with Docker stopped every command of the binary fails, `get
actors` and `--help` included.

**Change.** A constructor that cannot fail, `DockerRuntime::new()`, which resolves the host at its first call. Every
problem then comes back as the error of that call, which the container actor already handles with its backoff.
`connect()` stays for a host that wants to fail at start. The guide uses `new()`.

## 2. Containers stay after their end

"A container that ended after its create stays until `Remove`" (`docs/guide/containers.md`). `ContainerSettings`
(`crates/cicada-containers/src/actor/mod.rs:494-522`) has no setting that removes it. Every job a developer tries
leaves a stopped container behind, and every flow has to send `Remove`.

**Change.** A setting `remove_on_end`, on by default: once the end is reported and the logs and outputs are
collected, the actor removes the container itself. `Remove` on a container that is already gone is not an error. A
host that inspects ended containers by hand turns the setting off. This changes a default: mark it **BREAKING** in
the changelog with the one line a host adds to keep the old behaviour.

## 3. The first run of a large image

`ContainerJob::MAX_TURN` is `None` by default, which is the node's limit for a turn (`actor/mod.rs:152`, `:678`).
Find out what happens when pulling the image takes longer than one turn may: is the pull lost and started again, or
does the job fail? If either, make the first run of a large image work without a setting: a default for the
container actor that covers a pull, or a pull that goes on across turns. Write the test first.

## Done when

- [ ] A test: `DockerRuntime::new()` with a socket path that does not exist returns a runtime, and its first call
      returns `DaemonUnavailable`.
- [ ] A test with `FakeRuntime`: a job ends; after its end is reported the container is gone; a `Remove` sent
      afterwards changes nothing and fails nothing.
- [ ] A test: with `remove_on_end` off, the container stays until `Remove`, as today.
- [ ] A test with `FakeRuntime`: a pull that takes longer than the node's turn limit still ends in a running
      container, without a second pull from the start.
- [ ] `docs/guide/containers.md` is updated for all three.

## Check

```sh
cargo test -p cicada-containers --all-features
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs
```

## Out of scope

Running a container in one call: C02.

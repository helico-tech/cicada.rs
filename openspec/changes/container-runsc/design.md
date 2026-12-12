# Design

A host can run a container under another OCI runtime than the daemon's default, such as gVisor's `runsc`, so an agent
with a shell does not share the machine's kernel (ADR 0097). The host picks it, per image of the agents' catalog; an
author cannot. Version: the batch's unreleased version; nothing breaks for code (both structs are `non_exhaustive`).

## Decisions

1. **`ContainerSpec::runtime: Option<String>`**, `None` by default, the daemon's default runtime. The spec's check
   takes a name of 1 to 64 characters, a letter or digit then letters, digits, `.`, `_` or `-`, as Docker names
   runtimes; no list of names, unlike `sysctls`: which runtimes exist is the daemon's admin's choice, and the host,
   not an author, sets the name. Not taken: a list (`runsc`, `kata-runtime`, …) that a new runtime would have to wait
   for.

2. **`DockerRuntime`** passes it as `HostConfig.Runtime`. A name the daemon does not know fails `create` with Docker's
   own message as `ErrorKind::InvalidSpec`, as a retry cannot cure it. `FakeRuntime` keeps the name on the container
   it records, so a test can read it, and accepts any name.

3. **The agents' catalog.** `ImageConfig::runtime` (`runtime` in the config, optional), checked as decision 1 when the
   catalog is built (`CatalogError`), resolves into `ResolvedImage::runtime`, which the agent container sets on its
   spec. `RunSpec` gains nothing. `ResolvedImage` is in the run's state and so in both host types' contracts: the
   field is left out of the JSON when `None`, but the schema changes, so `AGENTS_VERSION` rises from 0 to 1 (ADR
   0100), and the snapshots in `crates/cicada-agents/tests/contracts` are recorded again.

4. **E2E.** `ContainerDockerTest` gains a step: a container with the runtime `cicada-no-such-runtime` fails `create`
   with `InvalidSpec` and leaves no container. gVisor itself is not installed on the test machines (out of scope), so
   no step runs under it.

## Breakage

- Nothing breaks for code. Each host type of `cicada-agents` replaces its registration in a rolling upgrade
  (`AGENTS_VERSION` 1), with no host action.
- Handoff: the field in the containers guide (with gVisor's install pointer), `runtime` in the agents guide's catalog
  section, and the upgrade note for the type version.

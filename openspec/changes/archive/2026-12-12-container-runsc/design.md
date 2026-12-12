# Design

A host can run a container under another OCI runtime than the daemon's default, such as gVisor's `runsc`, so an agent
with a shell does not share the machine's kernel (ADR 0097). The host picks it, per image of the agents' catalog; an
author cannot. Version: the batch's unreleased version; nothing breaks for code (both structs are `non_exhaustive`).

## Decisions

1. **`ContainerSpec::runtime: Option<String>`**, `None` by default, the daemon's default runtime. A public check,
   `check_runtime_name`, takes a name of 1 to 64 characters, a letter or digit then letters, digits, `_` or `-`; the
   spec's check and the agents' catalog both call it. No `.` (review B2): Docker 23 and later pass an unknown name with
   a dot to containerd as a shim name, which fails only at start, not at `create`. No list of names, unlike `sysctls`:
   which runtimes exist is the daemon's admin's choice, and the host, not an author, sets the name. Not taken: a list
   (`runsc`, `kata-runtime`, …) that a new runtime would have to wait for.

2. **`DockerRuntime`** passes it as `HostConfig.Runtime`. A name the daemon does not know fails `create` with Docker's
   own message as `ErrorKind::InvalidSpec`, as a retry cannot cure it. `FakeRuntime` runs the same form check and keeps
   the name on the container it records, so a test can read it.

3. **gVisor and `/out`** (review B1). By default gVisor keeps a container's writes to its own file system inside the
   sandbox, so `copy_out` from the host side would find `/out` empty and every agent run would end `noEndFile`. The
   daemon's `runsc` entry must therefore run with `--overlay2=none`; the rustdoc of the field and the guides say so,
   and an agent run whose image names a runtime and whose `end.json` is missing says in its `message` that the
   daemon's runtime may keep the container's writes (naming that flag for `runsc`). Not taken: `/out` on a volume,
   which changes how every run's outputs are read for the sake of one runtime.

4. **The agents' catalog.** `ImageConfig::runtime` (`runtime` in the config, optional), checked by
   `check_runtime_name` when the catalog is built (`CatalogError`), resolves into `ResolvedImage::runtime`, which the
   agent container sets on its spec. `RunSpec` gains nothing and still refuses a field it does not know.
   `ResolvedImage` is in the run's state and so in both host types' contracts: the field is left out of the JSON when
   `None`, but the schema changes, so `AGENTS_VERSION` rises by one, unless this release already raised it (ADR 0100),
   and the snapshots in `crates/cicada-agents/tests/contracts` are recorded again.

5. **No read-only root** (review B3). The agent-run design left it to this change; it stays out: `/in`, `/out`, `/work`
   and `/tmp` would need writable mounts, and `copy_in` cannot write into a tmpfs. The rustdoc line of
   `AgentContainer` that promised it is reworded.

6. **E2E.** `ContainerDockerTest` gains a step: a container with the runtime `cicada-no-such-runtime` fails `create`
   with `InvalidSpec` and leaves no container. gVisor itself is not installed on the test machines, so no step runs
   under it; the handoff says that a run under `runsc` was not tried here.

## Breakage

- Nothing breaks for code. Each host type of `cicada-agents` replaces its registration in a rolling upgrade
  (`AGENTS_VERSION` 1), with no host action.
- Handoff: the field in the containers guide (with gVisor's install pointer and `--overlay2=none`), `runtime` in the
  agents guide's catalog section, that no run under `runsc` was tried in Cicada's tests, and the upgrade note for the
  type version.

## Design review

Round 1 (`container-runsc.design.1`, not yet): B1 `--overlay2=none` required and named in a run's message (decision
3); B2 no `.` in a name (decision 1); B3 no read-only root (decision 5); B4 the proposal's test line and the catalog's
scenario. Notes taken: `AGENTS_VERSION` by one unless already raised, one public check for both crates, the fake runs
it, a spec cannot name a runtime.

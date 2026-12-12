# Docs handoff for container-runsc

Version: 0.36.1. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A container can run under another OCI runtime than the Docker daemon's default, such as gVisor's `runsc`, so an agent
with a shell does not share the machine's kernel (ADR 0097). The host picks it; an author cannot.

- `cicada-containers`: `ContainerSpec::runtime: Option<String>`, `None` by default (the daemon's default runtime,
  `runc` on most machines). `DockerRuntime` passes it as `HostConfig.Runtime`. The new public
  `cicada_containers::check_runtime_name(name) -> Result<(), ContainerError>` checks the form only: 1 to 64
  characters, a letter or digit first, then letters, digits, `_` or `-`. No `.`: Docker 23 and later pass an unknown
  name with a dot to containerd as a shim name, which fails only at start. `create` refuses a malformed name with
  `InvalidSpec` before anything is made, on Docker and on `FakeRuntime`; the fake keeps a valid name on the spec it
  records. A well-formed name the daemon does not know fails `create` with Docker's own message
  (`unknown or invalid runtime name: …`) as `InvalidSpec`, and no container is left.
- `cicada-agents`: the catalog's image entry takes an optional `runtime` (`ImageConfig::runtime`). `Catalog::new`
  checks it with `check_runtime_name` and refuses a bad one with a `CatalogError` whose entry is `images.<name>`. It
  resolves into `ResolvedImage::runtime` (left out of the JSON when none), and the agent container sets it on its
  spec. `RunSpec` gains nothing: a spec with a `runtime` field fails to parse, as any unknown field does.
- A run whose image names a runtime and whose `/out/end.json` is missing ends `failed` (`noEndFile`) with a message
  that adds: `the container ran under the runtime "<name>", which may keep the container's writes from the outputs`,
  and for `runsc` `; the daemon's runsc needs --overlay2=none`.
- `AGENTS_VERSION` goes from 0 to 1, as `ResolvedImage` is in both host types' contracts. Both types' version is now
  the host's `Runs::VERSION` plus 1 (2 with the default `VERSION` 1).
- The container's root file system stays writable (the agent-run design had left a read-only root to this change):
  `/in`, `/out`, `/work` and `/tmp` would each need a writable mount, and `copy_in` cannot write into a tmpfs. The
  rustdoc of `AgentContainer` says so now.

Proved by `the_runtime_of_a_spec_is_the_host_configs_runtime`, `a_malformed_runtime_is_refused_before_the_body_is_made`
and `docker_refusing_an_unknown_runtime_is_an_invalid_spec` (`crates/cicada-containers/src/docker/map.rs`),
`runtime_names_are_checked_for_their_form` and `a_malformed_runtime_fails_the_specs_check` (`spec.rs`),
`the_fake_refuses_a_malformed_runtime_and_keeps_a_valid_one` (`fake.rs`), the doc example of `check_runtime_name`,
`an_image_under_runsc_runs_its_container_under_runsc` (`crates/cicada-agents/tests/run.rs`),
`a_malformed_runtime_in_the_catalog_names_the_image` and `an_images_runtime_is_resolved_with_it` (`catalog.rs`),
`a_spec_that_names_a_runtime_fails_to_parse` (`spec.rs`), `no_end_file_under_a_runtime_says_it_may_keep_the_writes`
(`crates/cicada-agents/src/end.rs`), and the E2E step
`an_unknown_runtime_fails_create_and_a_malformed_one_makes_nothing` of `ContainerDockerTest`. No test runs a container
under gVisor: it is not installed on the test machines.

## 1. Containers guide: the runtime field

**Where.** `docs/guide/containers.md`, `Runtime calls`, after the paragraph on `ulimits`.
**Text.** `runtime` (from 0.36.1) names the OCI runtime the daemon runs the container under, such as gVisor's `runsc`
(`spec.runtime = Some("runsc".into())`); `None`, the default, is the daemon's default runtime. Which runtimes exist is
the daemon admin's choice: install gVisor and register `runsc` in Docker's `daemon.json` (gVisor's own install guide,
https://gvisor.dev/docs/user_guide/install/). The name is checked for its form only, by the public
`check_runtime_name`: 1 to 64 characters, a letter or digit first, then letters, digits, `_` or `-`; another fails
`create` with `InvalidSpec` before anything is made. A `.` is refused, as Docker would pass such a name to containerd
and fail only at start. A well-formed name the daemon does not know fails `create` with Docker's message as
`InvalidSpec`. The fake checks the form the same way and knows every well-formed name.
**Caveats.** gVisor by default keeps a container's writes to its own file system inside the sandbox, so `copy_out`
from the host side finds nothing (an agent run then ends `noEndFile`). Register `runsc` with `--overlay2=none`, for
example `"runtimes": {"runsc": {"path": "/usr/local/bin/runsc", "runtimeArgs": ["--overlay2=none"]}}`. No run under
`runsc` was tried in Cicada's tests; only an unknown runtime is tested against Docker.

## 2. Agents guide: `runtime` in the catalog

**Where.** `docs/guide/agents.md`, `The run spec and its catalog`, the sentence "An image entry may also set `pull`
…".
**Text.** An image entry may also set `runtime`, the OCI runtime its runs' containers run under, such as `runsc` for
gVisor, so an agent with a shell does not share the machine's kernel. Only the host's catalog names it; a spec with a
`runtime` field fails to parse. `Catalog::new` refuses a malformed name with a `CatalogError` for
`images.<name>`; the daemon must have the runtime, or the run's container fails to create and the run ends
`notStarted`. For `runsc`, the daemon's entry needs `--overlay2=none` (link to the containers guide's `runtime`
paragraph); without it a run ends `failed` (`noEndFile`) and its message says that the runtime may keep the
container's writes.
**Caveats.** No run under `runsc` was tried in Cicada's tests. The container's root file system stays writable
(`/in`, `/out`, `/work` and `/tmp` are on it); if the guide lists the hardening of the agent container (`Running a
run` or `Inside the container`), say there is no read-only root.

## 3. Agents guide: versions

**Where.** `docs/guide/agents.md`, `Versions`: "plus `AGENTS_VERSION`, Cicada's part (0 in 0.36.0)".
**Text.** `AGENTS_VERSION` is 1 since 0.36.1, which added the image's `runtime` to the resolved run (0 in 0.36.0).

## 4. Upgrade guide: 0.36.1

**Where.** `docs/how-to/upgrading.md`, a section `Upgrade to 0.36.1` (or the batch's section, if another change of
0.36.1 opens it).
**Text.** **The agent run and container types' contracts change once, in a rolling upgrade.** `AGENTS_VERSION` goes
from 0 to 1, as the resolved image gains the optional `runtime`. The first 0.36.1 node to start replaces both types'
registrations; the host raises no `VERSION`. From then on 0.36.0 nodes claim no more turns of these types
(link `../operations.md#changing-a-contract`, `Changing a contract`). A run saved by 0.36.0 reads unchanged: the field is
left out when none. Record the contract snapshots of the run and container types again with
`CICADA_UPDATE_CONTRACTS=true`: they gain the field `runtime` and their version rises by one. Nothing breaks for
Rust code: `ContainerSpec`, `ImageConfig` and `ResolvedImage` are `non_exhaustive`.

## 5. Architecture

**Where.** `docs/architecture.md`, the `cicada-containers` and `cicada-agents` rows of the crate table; the
`cicada-agents` row ends "Both types' version is the host's `Runs::VERSION` plus `AGENTS_VERSION`".
**Text.** `cicada-containers`: a container may name its OCI runtime (`ContainerSpec::runtime`, checked by
`check_runtime_name`). `cicada-agents`: the catalog names an image's runtime, set on the run's container;
`AGENTS_VERSION` is 1 since 0.36.1.

## Blocking

None.

## Status

Proposed text only; no protected file was edited. Checks run: `cargo test -p cicada-containers --all-features` (460
passed), `cargo test -p cicada-agents --all-features` (49 passed), `CICADA_E2E=1 CICADA_E2E_ONLY=ContainerDockerTest`
(46 passed, the new step included), `cargo test -p cicada-examples --doc` (91), `--test docs` (11) and `--test skill`
(18), clippy, fmt, `scripts/ci/dependency-trees.sh` and `openspec validate container-runsc --strict`. No run under
gVisor was tried.

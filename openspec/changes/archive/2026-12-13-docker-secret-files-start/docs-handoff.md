# Docs handoff for docker-secret-files-start

Version: 0.37.0, the unreleased version; this change is a fix (under Fixed, and a sentence at the end of the
section's summary). Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

- `cicada-containers`: `DockerRuntime::start_with_files`, and `start` of a container made with `secret_files`, now
  return once they have written the files and closed their side of stdin. Before, they read Docker's stdin attach to
  its end, which Docker may hold open until a `StdinOnce` container stops: a start of a container that kept running
  could last as long as the container (13 to 30% of such starts on OrbStack). The container actor's `Stop`, `Remove`
  and deadline waited behind that start, up to its 35-minute turn limit. Every release from 0.28.1 to 0.36.3 has it.
  In 0.37.0 it was found through the agent run's new door, whose run lost the door's usage when the door's start hung;
  no released version has a door.
- Files that did not arrive are still the wrapper's to report: the container exits 1 before its command runs, with
  `cicada: the secret files did not arrive` in its logs, as before. No public API, wire format, contract, schema or
  guarantee change.
- The rustdoc of `DockerRuntime` (the secret files bullet) now says the start returns after closing stdin, without
  waiting for the attach to end.

Proof: the step `long_running_containers_with_secret_files_start_within_10_seconds` of `ContainerDockerTest`
(`e2e/tests/suite/container_docker.rs`): twenty containers whose command reads stdin to its end, prints a marker and
its secret file, then sleeps 5 minutes; nineteen started with a file and one with `start` and none, each start within
10 seconds, each running and each with its file and its stdin ended. `AgentRunDockerTest` passes in full.

## 1. The fix in the upgrade guide

**Where.** `docs/how-to/upgrading.md`, the section for 0.37.0 (`Upgrade to 0.37.0`, once written).

**Text.** Hosts on 0.28.1 to 0.36.3 whose own containers with secret files run for more than a moment: a start of such a
container could hang until the container exited, and its actor could not stop it or enforce its deadline meanwhile.
0.37.0 fixes it; nothing to change in the host. See the changelog's `Fixed` entry.

**Caveats.** Nothing to migrate. A container actor stuck in such a start on an older node is freed only when the
container ends or the turn limit (35 minutes) passes; upgrading the node does not shorten a turn already running.

## 2. Secret files in the containers guide (optional)

**Where.** `docs/guide/containers.md`, `Secret files`.

**Text.** Optional: `start_with_files` returns once the files are written and stdin is closed; it does not wait for
the command. Whether the files arrived shows in the container: if stdin ends early, it exits 1 before its command with
a `cicada:` message in its logs. The guide already says the second part; the first may not need saying.

**Caveats.** None.

## Blocking

None.

## Status

Proposed text only; no protected file was edited. Checks run on this branch before its rebase onto main `d7ae84f7`:
`cargo test -p cicada-containers --all-features` (478 passed, 0 failed); `cargo fmt --all --check`; `cargo clippy -p
cicada-containers -p cicada-e2e --all-targets --all-features -- -D warnings`; `bash scripts/ci/feature-builds.sh`;
`openspec validate docker-secret-files-start --strict`. On OrbStack (Docker 29.4.0): `ContainerDockerTest` with the
new step and the old start failed twice (3 and 2 of 20 starts past 10 s); with the fix it passed twice (48 of 48).
`AgentRunDockerTest` passed in full twice (12 of 12).

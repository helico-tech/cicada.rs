# Docs handoff for sandbox-network

Version: 0.37.0 (BREAKING). Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

Each agent run gets an `internal`, `isolated` Docker network of its own, and its agent container joins it as `agent`
instead of having no network. Nothing else is on it yet, so the agent still reaches no host; the door joins it in
`sandbox-door-container`. Claude Code runs still cannot reach a model.

Public items:

- `cicada-containers`: `ContainerRuntime::remove_network(name) -> Result<NetworkRemoval, ContainerError>`, required
  (no default); `NetworkRemoval` (`Removed`, `Absent`, `InUse`); `Method::RemoveNetwork` and `Call::RemoveNetwork` of
  the fake. `ContainerJob::networks(&request) -> Vec<NetworkSpec>`, empty by default. Docker's answer to
  `ensure_network` when its address pools are used up is now `Conflict` (it is a 400, so it was `InvalidSpec`, on
  Docker 29; a 404, so `Other`, on older ones).
- `cicada-agents`: `ContainerRequest.network: Option<RunNetwork>`; `RunNetwork { name, run }` with `RunNetwork::new`;
  `RUN_LABEL` (`cicada.agent-run`); `AGENTS_VERSION` 3.

Proven by: the fake's `remove_network_…` tests and `used_up_address_pools_are_a_conflict` (unit tests of
`cicada-containers`); in `crates/cicada-containers/tests/actor.rs` `a_jobs_network_is_ensured_before_each_create`,
`remove_removes_the_network_after_the_container`, `the_last_container_of_a_shared_network_removes_it`,
`a_network_the_runtime_refuses_ends_not_started_and_creates_nothing`,
`another_error_of_a_network_backs_off_and_the_next_poll_starts_it`,
`a_network_removal_that_keeps_failing_ends_removed_at_the_maximum` and
`a_job_without_networks_makes_and_removes_none`; `a_network_removal_that_keeps_failing_logs_one_warning_naming_it` in
`tests/warnings.rs`; in `crates/cicada-agents/tests/run.rs` `the_container_is_a_hardened_child_with_the_runs_inputs`,
`the_runs_network_is_internal_isolated_labelled_and_ensured_before_the_create` and
`a_request_saved_without_a_network_keeps_none`; the E2E steps
`ContainerDockerTest::remove_network_keeps_one_in_use_and_never_takes_an_id_prefix` and
`AgentRunDockerTest::a_run_has_no_way_out_and_its_network_goes_with_it`. No guarantee row changes, no doctest or
example changes, no new heading is needed by a check.

## 1. The run's network, for the agents guide

**Where.** `docs/guide/agents.md`: the bold paragraph after the intro ("Command runs work end to end…"), `Running a
run`, the paragraph `**The container.**`, and `Versions`.
**Text.**

- The intro: the container is on a network of the run's own with no route out, not "no network"; the door that gives
  the agent its model still comes later.
- `**The container.**`: replace "with no network at all" with: on its run's own network and no other, named after the
  container with `-net` (`<prefix><random id>-net`), where the container is `agent`. The network is `internal` (no
  route out) and `isolated` (no address on the Docker host, so the host and its published ports are out of reach), and
  carries the label `cicada.agent-run` (`RUN_LABEL`) with the run's address. The container actor makes it before it
  creates the container and removes it after it, at the run's end and on cancel.
- Requirements: agent runs need Docker 28 or later (isolated networks), where the container runtime alone needs 25. On
  an older Docker the run ends `notStarted` with Docker's message, which names Docker 28.
- Capacity: each run in progress holds one bridge network, from its create until its `Remove`, the read of `/out`
  included, and Docker's default address pools give about 30 (31 /16 and /20 subnets, minus the networks the daemon
  already has), so they bound the runs one daemon has in progress at once. A run past
  them ends `notStarted` at once with Docker's "all predefined address pools have been fully subnetted". Widen them with
  `default-address-pools` in the daemon's `daemon.json` (for example `{"base": "10.200.0.0/16", "size": 24}` gives 256
  networks), as a run needs only a few addresses.
- A network left behind (the removal failed `max_errors` times in a row, with a warning naming it) is the operator's:
  `docker network prune --filter label=cicada.agent-run` removes those no container uses.
- `Versions`: `AGENTS_VERSION` is 3 since 0.37.0, which added the container request's `network` (2 since 0.36.3, which
  added `changes`; the guide still says 1).
**Caveats.** A run saved before 0.37.0 whose container request has no network keeps running with no network, and no
network is made or removed for it. Do not promise that the agent can reach anything yet: nothing else is on the
network.

## 2. Docker 28 and the address pools, for operations

**Where.** `docs/operations.md`, `Containers and Docker placement`.
**Text.** The requirement and capacity bullets of item 1, short: agent runs need Docker 28; each agent run in progress
holds one bridge network, from its create until its `Remove`, the read of `/out` included; widen
`default-address-pools` on a daemon that has more than about 30 in progress at once; prune a left network with
`docker network prune --filter label=cicada.agent-run`.
**Caveats.** Factory's and skynet's Docker hosts must run Docker 28 before they take this release (design review
round 1, Q1, open with the owner).

## 3. Networks of a container job, for the containers guide

**Where.** `docs/guide/containers.md`: the table of `Runtime calls` (the row of `ensure_network`), `Define a job` (or
`Rules for hosts`), and `Write or wrap a runtime`.
**Text.**

- Runtime calls: `remove_network(name)` removes the network named exactly `name` and answers `NetworkRemoval`:
  `Removed`; `Absent` when there is none; `InUse`, keeping it, while a running container is attached. A created or
  exited container keeps no network (as on Docker). An id or a prefix of one removes nothing: the Docker backend
  inspects the name and deletes the id it found. Docker's 403 and 409 for active endpoints are `InUse`. And:
  `ensure_network` answers `Conflict` when Docker's address pools are used up.
- A job's networks: `ContainerJob::networks(&request)` names networks the actor owns for a container; the job's
  `spec` attaches the container to them (`Networking::Attach`). The create step ensures each after it built the spec
  and the inputs and before the create, again when the step runs again. `Unsupported` (such as Docker before 28 for an
  isolated network), `InvalidSpec` and `Conflict` (other flags under that name, used-up address pools) end the
  container `failed` as `notStarted` at once with the runtime's message, and nothing is created; another error counts
  and backs off. After `Remove` removed the container, the actor removes each: `InUse` and `Absent` are no errors, so
  when several containers share a network, the last one removes it. The container's removal keeps trying as before;
  once it is gone, a network's removal counts its errors from 0 and, at `max_errors`, logs a warning naming the
  network and ends `Removed`, leaving the network to the operator. The networks come from the request, so
  `CONTAINER_VERSION` stays; a host that adds networks to a request raises its own `VERSION`.
- Write or wrap a runtime: `remove_network` is required, with no default, as one that removes nothing would leave a
  network behind for each container of a job that has one. A wrapper forwards it like the other methods.
**Caveats.** A job that removes its container with `Remove` before any create never made its network; its removal
finds it `Absent`.

## 4. The architecture's rows

**Where.** `docs/architecture.md`, the `cicada-agents` row (and the `cicada-containers` row if it lists the runtime's
calls).
**Text.** In the `cicada-agents` row, replace "a container job: no network" with "a container job on the run's own
internal, isolated network, which the container actor makes before the container and removes after it", and say
`AGENTS_VERSION` is 3 since 0.37.0 (the row says "1 since 0.36.1"). Where the `cicada-containers` row or section names
the runtime's calls, add `remove_network`, and that a container job may own networks (`ContainerJob::networks`).
**Caveats.** None.

## 5. Upgrade to 0.37.0

**Where.** `docs/how-to/upgrading.md`, a new `Upgrade to 0.37.0` above `Upgrade to 0.36.1` (or the last section).
**Text.**

- A `ContainerRuntime` of your own, such as a test runtime or a wrapper of `DockerRuntime`, implements
  `remove_network(name)`: a wrapper forwards it; a test runtime can answer `Ok(NetworkRemoval::Absent)` when it keeps
  no networks.
- Agent runs need Docker 28 or later on every daemon that runs agent containers, and each run in progress holds one
  bridge network, from its create until its `Remove`, the read of `/out` included (item 1's capacity).
- `AGENTS_VERSION` is 3, so the agent run and container types' versions rise and, in a rolling upgrade, the new nodes
  take them over; record the contract snapshots of your agent types again with `CICADA_UPDATE_CONTRACTS=true` (the
  container's request gains the optional `network`). Runs saved before keep no network until they end.
- A container job's `networks` is new and empty by default: no change for other jobs.
**Caveats.** A rollback below 0.37.0 while runs have networks: the old nodes cannot take over the raised types, as for
any version raise.

## Blocking

None.

## Status

Built on `main` at the `Ready sandbox-network` commit. Checks run on the branch: `cargo fmt --all --check`; `cargo
clippy --workspace --all-targets -- -D warnings`; `cargo clippy -p cicada-containers --all-targets --all-features --
-D warnings`; `cargo test --workspace` with PostgreSQL (5032 passed, 0 failed; it includes the docs, skill and
doctest checks of `cicada-examples`); `bash scripts/ci/feature-builds.sh`; `openspec validate sandbox-network
--strict`; and on this Mac's Docker 29.4 the E2E class `AgentRunDockerTest` (7 passed) and the step
`ContainerDockerTest::remove_network_keeps_one_in_use_and_never_takes_an_id_prefix` (1 passed). Rebased on `main`
`bd7e1df8` after `sandbox-door-image` landed, with the two 0.37.0 changelog sections merged into one; then again fmt,
workspace clippy, `cargo test -p cicada-containers -p cicada-agents --all-features` (553 passed), `cicada-examples`
`--test docs` (11) and `--test skill` (18), and `openspec validate --strict`, all passing. All text above is proposed;
none of it is written in the protected docs yet.

# Design

The first piece of the door line (ADR 0097): each agent run gets an `internal`, `isolated` Docker network of its own,
and its agent container joins it instead of having none. Nothing else is on it yet, so the agent reaches no host, as
today; `sandbox-door-container` adds the door to it. Version: the next minor, as this is **BREAKING** (Docker 28 and a
new required runtime method).

## Decisions

1. **The runtime removes one network.** `ContainerRuntime::remove_network(name)` answers `NetworkRemoval`:
   `Removed`, `Absent`, or `InUse` when a running container still uses it (Docker answers 403 for active endpoints,
   and 409 on some versions; both mean in use). It removes only the network named exactly `name`: Docker's delete also
   takes an id or an id's prefix, so the Docker runtime inspects first and deletes by the id it found under that name
   (round 1, note 2). `DockerRuntime` and `FakeRuntime` implement it; the fake counts a network in use while a running
   container is attached, as Docker does. A required method, as a default that does nothing would leave networks behind: a host's
   own runtime must add it (BREAKING). Not taken: `sweep(label)` of a run label, which would also remove the run's
   other containers, such as the door, while they run.

2. **A container job owns its networks** (round 2, B2: a departure from ADR 0097 part 3, which has the flow make the
   network and remove it; only the container actor, pinned to the place's node, reaches that node's Docker, so each
   container actor of a run ensures the shared network and the last one removes it; recorded here, not in a new ADR,
   round 2, Q1, decided in the loop). `ContainerJob::networks(&self, request) -> Vec<NetworkSpec>`, empty by
   default. The container actor ensures each in its create turn, before it creates the container (`ensure_network`
   is safe to repeat, so a retried turn is fine); after its `Remove` removed the container, it removes each, and
   `InUse` or `Absent` is no error: the last container of a run removes their shared network (while another of its
   containers runs; Docker frees a network whose other containers are only created or exited, so the next removal
   finds it `Absent`). The container's own removal keeps trying, as now; a network's removal, once the container is
   gone, counts its errors from 0 and at `max_errors` logs a warning naming the network and moves on to `Removed`,
   leaving it to the operator (`docker network prune --filter label=cicada.agent-run`; round 1, B2; round 2, B1).
   Docker's answer when its address pools are used up is mapped to `Conflict` if it is not one already, so the run
   ends `notStarted` at once with Docker's message rather than retrying while it holds its permit and place (round 2,
   note 3); the builder checks Docker's status for it. An `Unsupported`,
   `InvalidSpec` or `Conflict` from `ensure_network` cannot heal: it ends the container `notStarted` at once with the
   runtime's message, as an `Unsupported` start with files does today (round 1, note 3). `CONTAINER_VERSION` stays:
   its rule covers the actor's messages and state, which do not change, and a job's `networks` come from its own
   request, whose type version a host raises (round 1, Q2, decided in the loop); the rustdoc of `networks` says so.

3. **The run's network.** The flow names it when it creates its container: the container's own name (the settings'
   prefix and the run's saved random id) with `-net`, so no two runs share it, even with a run key used again or two
   stores on one Docker (round 1, B1), and the E2E clean-up of the prefix finds it (round 2, note 2).
   `AgentContainer`'s request carries an optional `network` (`serde(default)`): its `name` and the run's address
   `run` for the label (round 2, note 1); none, for a state saved before the upgrade, keeps `Networking::None` and no
   networks (round 1, note 1), and its `networks` gives it `internal` and `isolated` with the label `cicada.agent-run` set to the
   run's address. The container joins it with the alias `agent` (`Networking::Attach`) instead of `Networking::None`.
   Its version rises, as its request changed (`AgentContainer::VERSION`; the contract snapshot is regenerated).

4. **Docker 28.** No check of its own: a run on an older Docker ends `notStarted` with the runtime's message, which
   names Docker 28 (decision 2). `AgentRuns`' rustdoc and the handoff say agent runs need Docker 28, the containers
   alone 25, and that each running run holds one bridge network, so Docker's default address pools (about 30
   networks) bound the runs a daemon runs at once unless the operator widens them (round 1, note 4).

## Tests

Fake runtime: the create ensures the network before it creates the container, and a retried create ensures it
again without error; `Remove` removes it after the container; `InUse` and `Absent` leave the actor's end as it was; an
`Unsupported` ensure ends the container `notStarted`; an agent run's spec attaches `agent` to its run's network, and
its `networks` is internal and isolated with the label; a request saved without a network keeps `Networking::None`;
an `InvalidSpec` ensure ends `notStarted`; a removal that keeps failing ends `Removed` after `max_errors` with a
warning. Docker (`container-docker`'s tests, where Docker is there):
`remove_network` of a network a running container uses answers `InUse`, of a free one `Removed`, of a missing one
`Absent`, and a name that is a prefix of another network's id removes nothing. E2E (`AgentRunDockerTest`): during a
command run its container is attached to its run's network and no other (inspected from the test), a TCP connect to
a public address with a short time-out fails, and after the run the network is gone (round 1, note 5).

## Breakage

- **BREAKING**: `ContainerRuntime` gains the required `remove_network`; a host's own runtime adds it. Agent runs need
  Docker 28. A rolling upgrade: the container and agent type versions rise, so the new nodes take them over.
- Handoff: the Docker 28 requirement and the address pools in the agents guide and the operations guide, with the
  prune of a network left behind; `remove_network` and `ContainerJob::networks` in the containers guide; the run's
  network in the agents guide; the `cicada-agents` row of `docs/architecture.md`, which says "no network"; the upgrade
  guide: a host's own `ContainerRuntime`, such as a test runtime, adds `remove_network` (round 2, note 5).
- E2E: the teardown of `e2e/src/lib.rs` removes the networks of its container prefix too.

## Design review

Round 1 (`sandbox-network.design.1`, not yet): B1 the network named after the run's saved random id; B2 a failed
removal counts as a removal error and moves on at `max_errors`. Notes taken: the request's field optional for older
states, the exact name and a running container, `InvalidSpec` and `Conflict` at once, the address pools, the E2E
check. Q2 decided in the loop: `CONTAINER_VERSION` stays. Q1 (whether Factory's and skynet's Docker hosts run 28) goes
to the owner before the release that holds this change.

Round 2 (`sandbox-network.design.2`, not yet): B1 the container-actor requirement on removals modified: the container
keeps trying, its networks stop at `max_errors`; B2 the departure from ADR 0097 part 3 stated with its reason (Q1,
decided in the loop: here, not a new ADR). Notes taken: the request's `network` with the run's address, the name from
the container's, the E2E teardown, used-up address pools at once, the last container while the other runs, the
handoff's architecture row and upgrade guide. No round 3: each fix is a line and a scenario.

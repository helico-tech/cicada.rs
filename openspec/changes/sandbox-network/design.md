# Design

The first piece of the door line (ADR 0097): each agent run gets an `internal`, `isolated` Docker network of its own,
and its agent container joins it instead of having none. Nothing else is on it yet, so the agent reaches no host, as
today; `sandbox-door-container` adds the door to it. Version: the next minor, as this is **BREAKING** (Docker 28 and a
new required runtime method).

## Decisions

1. **The runtime removes one network.** `ContainerRuntime::remove_network(name)` answers `NetworkRemoval`:
   `Removed`, `Absent`, or `InUse` when a container still uses it (Docker answers 403 for active endpoints, and 409 on
   some versions; both mean in use). `DockerRuntime` and `FakeRuntime` implement it; the fake keeps its networks'
   users, as its `sweep` does. A required method, as a default that does nothing would leave networks behind: a host's
   own runtime must add it (BREAKING). Not taken: `sweep(label)` of a run label, which would also remove the run's
   other containers, such as the door, while they run.

2. **A container job owns its networks.** `ContainerJob::networks(&self, request) -> Vec<NetworkSpec>`, empty by
   default. The container actor ensures each in its create turn, before it creates the container (`ensure_network`
   is safe to repeat, so a retried turn is fine); after its `Remove` removed the container, it removes each, and
   `InUse` or `Absent` is no error: the last container of a run removes their shared network. A failed removal is
   retried with the step's policy, then logged and left (the container is gone; a later operator sweep of the
   label finds the network). An `Unsupported` from `ensure_network` (Docker before 28) ends the container `failed` at
   once, `notStarted`, with the runtime's message, as an `Unsupported` start with files does today. `CONTAINER_VERSION`
   rises by the rule written there, so a node without the removal does not take the type over and leave networks.

3. **The run's network.** The flow names it when it creates its container: `cicada-run-` and the first 16 hex digits
   of the SHA-256 of the run's address, within Docker's name rules and stable across turns; `AgentContainer`'s request
   carries it, and its `networks` gives it `internal` and `isolated` with the label `cicada.agent-run` set to the
   run's address. The container joins it with the alias `agent` (`Networking::Attach`) instead of `Networking::None`.
   Its version rises, as its request changed (`AgentContainer::VERSION`; the contract snapshot is regenerated).

4. **Docker 28.** No check of its own: a run on an older Docker ends `notStarted` with the runtime's message, which
   names Docker 28 (decision 2). `AgentRuns`' rustdoc and the handoff say agent runs need Docker 28, the containers
   alone 25.

## Tests

Fake runtime: the create ensures the network before it creates the container, and a retried create ensures it
again without error; `Remove` removes it after the container; `InUse` and `Absent` leave the actor's end as it was; an
`Unsupported` ensure ends the container `notStarted`; an agent run's spec attaches `agent` to its run's network, and
its `networks` is internal and isolated with the label. Docker (`container-docker`'s tests, where Docker is there):
`remove_network` of a network in use answers `InUse`, of a free one `Removed`, of a missing one `Absent`. E2E
(`AgentRunDockerTest`): a command run on its network cannot open a connection out (`getent hosts` of a public name
fails, or a TCP connect to a public address), and after the run its network is gone.

## Breakage

- **BREAKING**: `ContainerRuntime` gains the required `remove_network`; a host's own runtime adds it. Agent runs need
  Docker 28. A rolling upgrade: the container and agent type versions rise, so the new nodes take them over.
- Handoff: the Docker 28 requirement in the agents guide and the operations guide; `remove_network` and
  `ContainerJob::networks` in the containers guide; the run's network in the agents guide.

# 0148. Agent runs in the stock server

Date: 2026-12-27

## Status

Accepted (2026-12-27, task N03). Builds on [ADR 0097](0097-an-agent-sandbox.md), [ADR
0108](0108-a-typescript-package-in-this-repository.md) and [ADR 0146](0146-a-worker-token-limited-to-actor-types.md).
Amends [ADR 0142](0142-an-output-store-in-the-stock-server.md): a worker over HTTP uses a folder that the user names, it
removes no old outputs, and the removal leaves what still runs.

## Context

The stock server left agent runs out, as they need a catalog. A team that writes no Rust had to drive Docker and the
sandbox itself, and its app then held the Docker socket and the key of the LLM.

The parts are there: the flow of a run and its two container jobs, a catalog in plain TOML, and tokens that may only
start a type. What was open is how a user gives the catalog, and where the outputs go when the process with Docker is
not the node.

## Decision

- **`CICADA_AGENTS` names the catalog, a TOML file, and `CICADA_AGENTS_SECRETS` a folder with a file for each secret.**
  With the first one `serve`, `dev` and `worker --server` host `cicada.agent-run`, `cicada.agent-container` and
  `cicada.agent-run.door`. Without it the server is as before. The start fails, and names the variable, when the catalog
  cannot be used, when it names a secret and there is no folder, and when there is no place for outputs that it can
  write to. A secret that cannot be read is a warning, as its file can come later.
- **The three contracts are pinned** in `docs/reference/contracts/`, as those of the ready-made actors. Their version is
  1 plus `AGENTS_VERSION`. The TypeScript package has their references, and `AgentRunFlow` to start a run.
- **The containers of runs are named `<CICADA_CONTAINER_PREFIX>agent-…`**, a prefix of their own, as two container types
  cannot share one. A job of `cicada.container` can have such a name too, with a key that starts with `agent-`. A
  runtime makes no two containers of one name, and those of runs end in a random id. So the prefix groups them, and
  proves nothing.
- **A worker over HTTP uses the folder that `CICADA_OUTPUTS` names**, for a runner on the machine of its node: the runner
  writes, and the node reads. This was refused before, with a warning. The folder of the image stays unused there, as it
  is of one container.
- **Each container's outputs have one writer**, the process that hosts its actor. So the locks of `FolderOutputStore`,
  which are of one process, are enough. Its reads see each write whole.
- **Only a node removes old outputs**, of a folder and of a bucket. A worker over HTTP does not know what still runs,
  and removed from a bucket by age before.
- **The node leaves what still runs.** `expire_except` of the output stores takes the names to leave. The server gives
  the containers of every job that has not ended, and every container of an agent run that has not, from its lists
  `ContainerJobs` and `FlowRuns`. A job has no name in its list until its first step is done, and a run stores its
  record before it asks for its container. So the name of a container job is made from its key, and while the containers
  of one run are not known, everything with the prefix of the runs stays. When the server cannot read the lists, or they
  are still being made, it removes nothing and looks again soon. The removal before the start, which makes room on a
  full volume, has no store to ask. So it leaves everything of agent runs.
- **The days count from the last write**, whether or not somebody has read the outputs.
- **The server builds `cicada-agents`**, and with it `cicada-sandbox` without its features. `dependency-trees.sh` checks
  that.

## Not chosen

- **The catalog in the store or over HTTP.** Who writes it decides what a run may reach. It belongs to who runs the
  process with Docker.
- **A copy of the outputs over HTTP.** It needs a protocol of its own, and a second place for files that both processes
  can reach. A bucket is there for two machines.
- **A check that the node and the runner see one folder.** The node can start first, or run without a runner. The guide
  says how a user sees that they do not.
- **Mark a run as read, and keep it until then.** Nothing says who has to read it, and a run that nobody reads would
  stay for good.

## Consequences

- A worker over HTTP that had a folder in `CICADA_OUTPUTS` now writes there, and does not start when it cannot.
- A bucket that only workers over HTTP name grows for good. The node must name it too, as it had to for its routes.
- The node and the runner need rights on one folder. As different users of a machine they share a group.
- The removal reads the list of the unended jobs each hour, and one more list for each agent run that goes on.
- The author of a run is what the caller says. So the catalog holds for every program that may start a run.

# 0132. Container jobs over HTTP

Date: 2026-12-26

## Status

Accepted (2026-12-26, task M19). Builds on [ADR 0057](0057-a-reconciled-container-actor.md),
[ADR 0124](0124-projections-find-their-types-by-contract.md), [ADR 0125](0125-one-openapi-document-per-node.md) and
[ADR 0128](0128-the-list-of-flow-runs.md). The base version of every container job's contract goes from 1 to 2. No
guarantee changes.

## Context

A container job was only an actor with a raw state, and its environment is in that state. No list said which jobs
failed and how long they took. The state had no times, and no name: a reader had to know the prefix of the host's
settings, and a changed prefix lost the containers of before.

## Decision

- **`ContainerState` keeps `name`, `startedAt` and `endedAt`**, all optional. The name is saved by the first step,
  before anything is made, and stays when the prefix changes. The start is when the actor saw the container started,
  also one it found after a crash; the end is when it recorded the end. Jobs saved before have none of them. A container
  that the actor first saw at its end, after a lost commit or errors of the runtime, has no start: the runtime trait
  does not tell it. So no start does not mean that it never ran.
- **A projection, `cicada.container-jobs`**, finds the types by contract: a type is a container job when it takes
  `Start`, `Stop`, `Remove` and `Poll` and its state has a `request` and a `phase`. So the jobs of a worker over HTTP
  are in it. The rules for versions, for a state that does not decode and for a missing declaration are those of ADR
  0128.
- **One word for the status**, made of the phase, the goal and the end, as a person asks which jobs failed, and not
  which exited with another code than 0.
- **The request is in no row and no answer.** Its environment can hold tokens. `GET /actors/{type}/{key}` has it. The
  end of one job can quote a part of it: its reason and the report of its outputs are in the words of the runtime or of
  the job's `spec`, which can name the image, a program or a path on the host. The view keeps them, as they say why a
  job failed; no row has them.
- **The view of one job asks the runtime where the container is**, by its name and the label of its prefix, and does not
  go by the pin: another node on the same Docker reads the log as well, and an unpinned job may run elsewhere. The label
  also tells a stranger's container of the same name.
- **Runtime and store get 2 seconds each, at the same time.** Whichever fails or does not answer has nothing, so a stuck
  Docker does not take the answer away.
- **What another job left is not shown**, as an older job of the same key can have left a container and a log under the
  name. How the job ended decides what is asked, as a missing start alone says nothing:
  - Nothing: a job that is new, one that ended `notStarted`, one that was stopped and no container was found, one that
    failed before 0.21.0 without a code and a log, whose end has no kind, and one whose end says that the name was
    taken.
  - Only the runtime, whose label says whose container it is: a job that ended `runtimeErrors`.
  - Both: any other job. Also one that was stopped without a container, that failed without a kind or that ended
    `runtimeErrors`, when it has a start, as the store was emptied before it. A deadline says so too: a job that started
    before 0.42.0 has only that.
- **The host names its types** in `ContainerRoutes`, by the actor or by its settings, as only the host knows the prefix,
  the runtime and the store. A type that it did not name is served from what the state says.
- **Scopes.** The list takes `read`. One job takes `worker` too: a script that starts a container sees how it ended with
  the token it has.
- **The bodies are in `cicada-core`**, as those of flow runs, since the client and the command line may not depend on
  `cicada-containers`. A row of the projection is the view of the list itself.

## Consequences

- A host that lists the jobs adds a row write for each change of a job: its start, its end, its removal. A poll writes
  none.
- A new node takes the container types over, and older nodes and workers run no more turns of them. Upgrade those that
  host a type together.
- `VERSION` of the projection rises with `CONTAINER_VERSION`, and with a change of the view of the list. Tests hold
  both.
- An ended log without a store and an archiver is the tail in the end, and the view says so.
- The last lines of a log can hold secrets, and whoever has a `read` or `worker` token reads them.

## Not chosen

- The environment with its values blanked: the names are the host's too, and a command can hold a token as well.
- The pin as the place of the container: wrong for a second node on one Docker and for an unpinned job.
- A row type of its own beside the view: two equal structs, and a mapping between them.
- A name computed only from the settings: it is wrong after a change of the prefix, and unknown for a worker's type.

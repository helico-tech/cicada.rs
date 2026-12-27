# 0116. A container in one call, and a request that is stopped with its run

Date: 2026-12-24

## Status

Accepted (0.41.0). Extends [ADR 0044](0044-flow-requests-waits-and-cancellation.md): the runner's cleanup does work of
its own before `Flow::on_cancel`. Builds on [ADR 0057](0057-a-reconciled-container-actor.md) and
[ADR 0085](0085-a-flow-as-the-caller-of-a-container-actor.md). No guarantee changes. Amended by
[ADR 0142](0142-an-output-store-in-the-stock-server.md) (2026-12-27): a `Run` has `outputs`, the files to keep, and
`cicada.container` is version 2.

## A container in one call

### Context

To run one container a host wrote a request type, a `ContainerJob` with a type name and a spec, a key, a create, a
start with a reply route and a wait. Everything but the image and the command was the same in every host.

### Decision

- `cicada-containers` has a ready-made job. `ContainerActor::generic(runtime, settings)` hosts it under the fixed type
  `cicada.container`, version 1, pinned in `docs/reference/contracts/`. Its request is a `Run`, saved in the state:

  ```json
  {"image": "alpine:3", "cmd": ["echo", "hello"], "env": {"A": "1"}, "cpuMillis": 1500, "memoryBytes": 536870912,
   "timeout": "PT10M"}
  ```

  A field that is not set is left out. A `Run` holds no secrets, mounts, networks or files: those need a job of the
  host's own.
- `ContainerSteps::container(id, run)` on a flow's `Step` saves the request `{id}`, which creates the actor as a child
  of the run, and the wait `{id}:wait`. The key has a random part, saved with the request: a run that was deleted and
  started again under its key does not adopt the container of its former life.
- `Containers::run` and `run_as` do it from host code over any `ActorCalls`. They need no new message: the actor is
  created with the goal `run`, and they read its state until it holds the end.
- `Containers::run` deletes its actor once the container is removed, as nobody knows its random key. It keeps the actor,
  and logs a warning that names it, when the container stays or stored outputs wait for their deletion, as only the
  actor would still act on them. `run_as` keeps its actor, which makes it safe to repeat.
- Every end is a value, also a failed one. `ContainerEnd` is `#[must_use]`, and `into_success()` makes an error of
  everything but exit code 0.
- `images` limits what the node runs, by the text of the request. Without it any image runs, and the guide says what
  that means on a node that others can reach.

### Consequences

- Whoever may create a `cicada.container` actor on a node without `images` runs any program on its Docker machine.
- The actor of `run_as` and of `step.container` stays in the store with its end until it is deleted, or its run is.

### Rejected

- An error for a non-zero exit code: it loses the log and the code of the usual case.
- More of `ContainerSpec` in `Run`, such as mounts and networks: each opens more of the machine to a request.

## A request that is stopped with its run

### Context

`Flow::on_cancel` is the flow's own code and does nothing by default. A run that was cancelled while it waited for a
container left that container running, unless its author had written the cleanup. A crate that adds steps to a flow
could not stop its own work.

### Decision

- `Target::on_cancel(message)` names, next to a request, the message that ends its work. It is saved in the entry of the
  request, as a `StoredMessage`:

  ```json
  {"kind": "send", "id": "scan", "to": "cicada.container/r1-scan-3f9a0c1d", "message": "…", "create": "child",
   "reply": true, "onCancel": {"type": "Remove", "payload": {}}, "at": "2026-12-24T10:00:00Z"}
  ```

  `onCancel` is left out when there is none. Only a request has one, as only a reply tells that the work ended.
- The cleanup of a cancelled or failed run starts with these requests, before `Flow::on_cancel` and over the same
  cleanup journal. In the order of the main journal it sends each its message, under `{id}:cancel`, unless the run has
  the reply. Then it waits for the reply of each under `{id}:wait`, unless a closed main wait names the request.
- Each send and each wait is one entry and one turn, like those of a flow, so a restart repeats nothing. An entry
  `{id}:cancel` in the cleanup journal decides for every later replay that the message was sent. Without one, the kept
  reply decides that it is not needed. The run never drops a kept reply, so both answers stay.
- The waits have no deadline. The target answers the first request when it ends.
- The runner refuses for good, with nothing sent: the message on a plain send, a request id over 93 characters with one,
  and a message that does not encode, holds a NUL or is more than 60 levels deep.
- `step.container` uses it with `ContainerMsg::Remove`.
- `FLOW_VERSION` stays 3, which no release has had.

### Consequences

- A run is `cancelled`, or `failed`, once the work it asked to stop has ended. A target that never answers leaves it
  `cancelling`; so does one that is gone, as a send to a missing actor is refused.
- The flow's own cleanup cannot wait on such a request again, and `Cleanup::cancel_flow` of the same request is refused:
  the ids are taken.
- "Ended" is what the target says. A container's actor gives up after 10 errors of Docker by default, about 6 minutes
  when the connection is refused and longer when calls hang. The run then ends while its container may still run, and the
  actor keeps trying to remove it.
- A request takes two of the 1,000 entries of the cleanup journal, so a run with more than 500 open ones cannot finish
  its cancel.
- A deleted run runs no cleanup. Its containers are left to the `OrphanWatch`.

### Rejected

- A helper for the flow's own `on_cancel`, such as `cleanup.remove_container("scan")`: a flow that forgets it leaves the
  container running.
- The container's actor looks at its run at each poll: a turn cannot read another actor.
- Sending the messages in the turn of the `Cancel`: a send that is refused would refuse the `Cancel`.
- A deadline for the waits: `cancelled` would no longer say that the work has ended. A target that can hang has a
  timeout of its own, as a container job has.

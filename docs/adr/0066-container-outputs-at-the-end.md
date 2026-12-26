# 0066. Container outputs at the end

Date: 2026-11-25

## Status

Accepted for container-output-collect. Builds on ADR 0057, ADR 0062 and ADR 0065.
Amended 2026-12-26 (task `M18`): before the create step makes a new container it removes what the store has under the
container's name, and so does a stop of a job that has made no container yet, so a job made again under its key does not
mix with the old one. An adopted container keeps what is stored, and a job whose host writes under the name before the
start turns it off (`ContainerJob::CLEAR_STORE`).
Amended 2026-12-26 (task `M24`): every writer, the actor and the `LogArchiver`, starts a stored log with an empty page at
a random cursor before the first line, and then appends after that. An append of the old container's lines that comes
after the store was emptied then gets `Conflict`; after no cursor it would have stored them in the new log. The random
cursor is `<second>:0` with a second before 1970. A runtime never gets it: a reader goes on from `LogEnd::read_from`,
`None` for it. One case is left: the new log has reached the very cursor that the late append follows, the same second and
the same count of lines in it.

## Context

At a container's end a host keeps the rest of its log and an output folder outside the container and tells the owner
what was kept (Factory). Done one container after another, one slow copy holds up the others (Factory issue 0005).

## Decision

- With a store on the actor (`ContainerActor::with_store`), an end the container ran for is first held as `pending` in
  a new phase `Collecting`, with `end` still empty, so a saved end still means a sent end. In its next turns the actor
  stores the rest of the log through the guarded append, a few pages per turn, then, when the job names outputs, does
  `copy_out` of that folder within its limits and `put_file` per file in one turn. A file the store refuses is skipped
  with its reason. Actors run in parallel, so a slow copy holds only its own actor.
- The turn that finishes records the end with the new optional field `outputs` (`stored`, `bytes`, `skipped`, the first
  10 skipped as `SkippedFile { path, reason }`, and `error`), sets `Ended` and sends it. A `Start` or `Remove` during
  `Collecting` gets the end once, after the collection. Retryable errors count as runtime errors; at the maximum in a
  row in `Collecting` the pending end is recorded and sent with its outcome and the error in `outputs`.
- The phase, the state field and the end's field change the contract of every container job type: a breaking release
  with ADR 0065's change (0.23.0). A state saved in `Collecting` cannot be read by 0.22.

## Consequences

The owner learns what was kept with the end itself. The job's `MAX_TURN` must cover a copy, and memory per collecting
container is at most its byte limit. Hosts on 0.22.x follow "Changing a contract" for their container job types.

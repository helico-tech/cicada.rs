# 0149. The routes of an agent run

Date: 2026-12-27

## Status

Accepted (2026-12-27, task N04). Builds on [ADR 0103](0103-transcripts-are-the-archived-container-log.md), [ADR
0141](0141-the-stored-files-of-a-container-job.md), [ADR 0146](0146-a-worker-token-limited-to-actor-types.md) and [ADR
0148](0148-agent-runs-in-the-stock-server.md). No guarantee changes.

## Context

The stock server hosts agent runs, and the app that asks for one has a token of `calls=cicada.agent-run`. With it the
app started a run and read its end. It could not see what the agent did, read the report, or stop it.

The parts were there but out of its reach. The transcript was a router that a host in Rust merged under a login of its
own. The files were under the container of the run, for a `read` token alone. A stop was a message to that container,
which the app may not send, and whose name it had to find in the state of the run.

The process with the containers is often not the node that answers. The runner then writes the log and the files to a
place that both can read.

## Decision

- **Four routes below `/agent-runs/{type}/{key}`**, addressed by the run: `GET …/transcript`, `GET …/files`,
  `GET …/files/content?path=` and `POST …/stop`. The start, the end and the cancel stay those of a flow.
- **Any node serves them.** The host names the type, its container prefix and the output store
  (`AgentRunRoutes::runs_elsewhere`); no catalog and no runtime. The stock server always does. Only a node that hosts
  the type of the containers asks its runtime, as only then the container is on its machine. Any other reads the stored
  log. An event is then about two intervals of 2 seconds late at most, and no `delta` comes.
- **The wire of the transcript stays.** The `id` is the `seq` of the event, which is the same in the container and in
  the store. So a reader goes on with `Last-Event-ID` wherever it connects, and gets each event once.
- **`end` says when events are missing**: its data is `{"cut": true}` when the reader knows it, and else `{}`. The
  `lastSeq` that the runner wrote in the end of the run decides. Without one it knows it from the mark of the cap in the
  stored log, and from a store that has nothing of the run.
- **They take `read` or `worker`, and the stop `worker`.** A limited token reaches the runs of a type in its `calls=`,
  as it may start, read and cancel them already. The files too, other than those of a container job: a run is started
  for what it leaves. A type that the token hosts is refused, as for the routes of a container.
- **The files are those below `/out`**, by a path relative to it. A path that is absolute or has `..` is a `400`. So the
  record of the run, which is beside that folder, is not among them. The headers are those of ADR 0141.
- **A stop goes to the container.** The run ends on its usual path, with a `RunEnd` whose outcome is `stopped`, its
  files and its costs. A cancel ends it `cancelled` without them, and stays as it is. A door that failed by itself no
  longer changes the end of a run that was stopped, such as when the pull of its image failed after the stop.
- **Before the run has asked for its container a stop is a `409`**, `agent-run-not-started`. A run that has ended, or is
  being cancelled, is a `204` that changes nothing.
- **`AgentRuns::routes` replaces `transcript_router`** and is described in the OpenAPI document, so the tokens of the
  node guard it. The errors are those of the node's other routes.

## Not chosen

- **A stream from the runner through the node.** It needs an open call from the runner for each run. A few seconds are
  short next to the minutes of a run.
- **A stop that the run remembers until it has a container.** It changes the state of the flow and what each of its
  steps does. A caller that cannot wait has the cancel.
- **The routes of container jobs for the app.** An app addresses a run by the key that it chose, and does not have to
  know its container.
- **`/out/report.json` as a path too.** Two ways to write one path make a client compare them.

## Consequences

- A token reads and stops every run of a type that it calls and whose key it knows, those of another app included.
- A node and a runner that do not share the output store give an empty transcript and no files. The `end` of the
  transcript then says that events are missing, and not that the store is the cause.
- A stop during the pull of the agent's image waits for that pull. The container then starts all the same and is
  stopped right after, as its actor makes and starts it in one turn. A short command can so do all its work, while the
  run ends `stopped`. A cancel sends the same `Stop`, so it is no way around this.
- The end of a transcript is not always the end of the run's events: without the transcript file the stored log can
  have reached its cap, or be removed. When the container of a run was lost, `end` does not show that its last event is
  missing; the `RunEnd` says `failed` with the reason `container`.
- A host that kept its own login over the transcript now has the files and the stop under it too.

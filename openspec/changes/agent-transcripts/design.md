# Design

People follow a run while it works (ADR 0097, part 8): an event on screen well under a second on the run's node, a
stored transcript for late viewers and other nodes, never a transcript in actor state. The stored part already exists:
the agent's stdout is its container's log, which a `LogArchiver` keeps in the output store with a cursor, under the
same key as the run's `/out`. So this change adds a filter to the archiver, the live hub and a reader; the SSE route
waits for `projection-api`'s shape (`agent-transcript-route`, split on 2026-12-12). Version: the batch's unreleased
version; nothing breaks.

## Decisions

1. **The store is the archived log.** `AgentRuns::archiver(settings)` gives a `LogArchiver` for the host's agent
   containers (the container actor's prefix, `R::CONTAINER_TYPE`), which the host runs as an app task as it runs one
   for its own containers. Each stdout line is kept as it came, so a newer image's fields survive an older node
   (`sandbox-runner` review note 3). Not taken: a `TranscriptStore` of its own, which would keep the same lines twice.

2. **`delta` is never stored** (ADR 0097). `ArchiveSettings` gains `keep: Option<Arc<dyn Fn(&LogLine) -> bool + Send +
   Sync>>`, none by default (every line, as now); a line it refuses is read past (the cursor moves) but not stored.
   The agents' archiver keeps a line unless it is stdout and parses as an event of kind `delta`; stderr and lines that
   are not events stay, for a person who looks into a broken run.

3. **The live hub.** `AgentRuns::follower()` gives a task the host runs on each node that runs agent containers. Each
   round (1 s) it lists the running agent containers on this node (the prefix label) and follows each new one with
   `follow_logs` from its start; each stdout line that parses as an event goes to a `TranscriptHub`, one
   `tokio::sync::broadcast` channel per run (1,024 lines; a viewer that falls behind gets `Lagged` and reads the store
   again). A container that ends closes its channel after its last line. A restarted node follows its running
   containers again from their start; a viewer skips what it has (decision 4).

4. **The reader.** `AgentRuns::transcript(system, run, from_seq)` gives a stream of `TranscriptLine { seq, line }`
   (the raw line): first the stored lines of the run's container from the store (`read_logs`, stdout, `seq ≥ from_seq`),
   then the hub's lines when the run's container is followed on this node, else the store again every 2 seconds (the
   archiver's interval), until the run has ended and the store holds no more. It skips any `seq` at or below the last it
   gave, so the store and the hub can overlap. It reads the run's container name from the run's state; one listing
   per call, not per line (`agent-run` review note 4).

5. **`follow_logs`' findings** (`container-follow` review), as this is its first user: the Docker follow is fused, so
   a read after its end returns the end as the fake does; the cursor's `Counter` keeps only the current second's
   count; the rustdoc of `ErrorKind::Conflict` and `Unsupported` names `follow_logs`; the fake's `fail_follows` says
   what it skips.

## Breakage

- Nothing breaks: `ArchiveSettings` is `non_exhaustive`; new items in `cicada-agents`.
- Handoff: the archiver and the follower in the agents guide's set-up, reading a transcript, `delta` not stored, the
  latency (under a second on the run's node, about 2 seconds elsewhere).

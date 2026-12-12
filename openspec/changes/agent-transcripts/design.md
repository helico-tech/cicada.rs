# Design

People follow a run while it works (ADR 0097, part 8): an event on screen well under a second on the run's node, a
stored transcript for late viewers and other nodes, never a transcript in actor state. The stored part already exists:
the agent's stdout is its container's log, which the container actor and a `LogArchiver` keep in the output store
with a cursor, under the same key as the run's `/out`. So this change adds a filter and a reader, and ADR 0103 says
where it departs from ADR 0097's part 8. The SSE route waits for `projection-api`'s shape (`agent-transcript-route`,
split on 2026-12-12). Version: the batch's unreleased version; nothing breaks.

## Decisions

1. **The store is the archived log** (ADR 0103). `AgentRuns::archiver(settings)` gives a `LogArchiver` for the host's
   agent containers (the label `cicada.container.prefix` with the agent containers' `ContainerSettings.prefix`), which the host runs as an app task as it does
   for its own containers; the container actor stores the rest of the log at the container's end, as now. Each stdout
   line is kept as it came, so a newer image's fields survive an older node (`sandbox-runner` review note 3). Not
   taken: a `TranscriptStore` of its own, which would keep the same lines twice.

2. **`delta` is never stored** (ADR 0097; review B1). `AgentRuns` wraps the host's `OutputStore` in `EventsOnly`,
   which drops from each page it appends the stdout lines that parse as an event of kind `delta` and passes the rest
   (stderr, lines that are not events, every other kind) and every other call through. The container actor (its
   `with_store`, which drains the log at the end) and `archiver()` both get the wrapper, so the output store never holds a delta (the end's `logTail` in the run's state can, as now).
   `ArchiveSettings` does not change.

3. **The reader.** `AgentRuns::transcript(system, run, from_seq)` gives a stream of
   `Result<TranscriptLine { seq, line }, TranscriptError>`, the raw line, each `seq` once and in order, skipping a
   line that does not parse as an event (a killed runner's broken last line); a store or runtime error it cannot get
   past is its last item, and the viewer reads again from its last `seq`. The run's container has *ended* when it is
   `Done`, `Cancelled` or `Failed` (`Cancelling` still runs).
   - An absent run answers `None`; a run whose container was never made (refused) gives an empty stream.
   - **Ended:** the events of `/out/transcript.jsonl` from the output store, whole (no `delta`, nothing cut); when that
     file is missing (the copy skipped it, collection gave up, a run that ended `noEnd` or `notStarted`, outputs
     removed by `output_retention`), the stored log; when both are gone, an empty stream. Then the stream ends.
   - **Running on this node** (its container is pinned here, or not pinned, as placement decides eligibility): read
     the store's `log_end` first, then the stored lines up to its count, then follow from that cursor, so no line falls
     between the two (review B2). After each end of a follow it inspects the container: running, follow again from the
     last cursor; missing (an image still pulling) or `Created`, look again after the archiver's interval while the
     run runs; ended, the stream ends; `Unsupported`, stop following and read as on another node. Other errors back
     off as the archiver does and count towards its limit. One Docker stream per viewer: viewers are people, so few.
   - **Running elsewhere:** the stored lines, then the store again every `ArchiveSettings.interval` of the host (longer
     while the archiver backs off) until the container ended, then as ended, from the last `seq`.

   Lines on stdout may be cut (`cut: true`, the runner's 15 KiB line cap); after the end the reader gives the whole
   events from `/out/transcript.jsonl`. It skips any `seq` at or below the last it gave, so the sources can overlap.

4. **ADR 0103** records the departures from ADR 0097 part 8: no `TranscriptStore` and no follower or hub, but the
   archived log and a follow per viewer; other nodes see events after the archiver's interval (about 2 seconds, more
   while it backs off), not about a second.

## Breakage

- Nothing breaks: new items in `cicada-agents`.
- Handoff: the archiver in the agents guide's set-up, reading a transcript, `delta` not stored, cut lines until the
  end, the latency on the run's node and elsewhere.

## Design review

Round 1 (`agent-transcripts.design.1`, not yet): B1 the filter in an output-store wrapper the actor and the archiver
share; B2 a follow from the store's cursor per viewer instead of a hub (Q1 decided in the loop); B3 the paths of an
absent run, a run without a container, the end and a follow error; B4 ADR 0103. Notes taken: `follow_logs`' fixes
move to `container-follow-fixes`, without the cursor `Counter` change; whole events after the end. The `agent-run`
review note 4 does not apply: reading the log lists no files.

Round 2 (`agent-transcripts.design.2`, not yet): B1 an unpinned container counts as this node's; B2 the follow loop
after each end (inspect; running, missing or created, ended, `Unsupported`, errors) and errors as the stream's last
item; B3 an ended run without `transcript.jsonl` falls back to the stored log. Notes taken: ended is `Done`,
`Cancelled` or `Failed`; `log_end` before the lines; the prefix label; the output store, not `logTail`, holds no
delta; the host's interval; broken lines skipped.

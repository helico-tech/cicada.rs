# Design

People follow a run while it works (ADR 0097, part 8): an event on screen well under a second on the run's node, a
stored transcript for late viewers and other nodes, never a transcript in actor state. The stored part already exists:
the agent's stdout is its container's log, which the container actor and a `LogArchiver` keep in the output store
with a cursor, under the same key as the run's `/out`. So this change adds a filter and a reader, and ADR 0103 says
where it departs from ADR 0097's part 8. The SSE route waits for `projection-api`'s shape (`agent-transcript-route`,
split on 2026-12-12). Version: the batch's unreleased version; nothing breaks.

## Decisions

1. **The store is the archived log** (ADR 0103). `AgentRuns::archiver(settings)` gives a `LogArchiver` for the host's
   agent containers (the container actor's prefix, `R::CONTAINER_TYPE`), which the host runs as an app task as it does
   for its own containers; the container actor stores the rest of the log at the container's end, as now. Each stdout
   line is kept as it came, so a newer image's fields survive an older node (`sandbox-runner` review note 3). Not
   taken: a `TranscriptStore` of its own, which would keep the same lines twice.

2. **`delta` is never stored** (ADR 0097; review B1). `AgentRuns` wraps the host's `OutputStore` in `EventsOnly`,
   which drops from each page it appends the stdout lines that parse as an event of kind `delta` and passes the rest
   (stderr, lines that are not events, every other kind) and every other call through. The container actor (its
   `with_store`, which drains the log at the end) and `archiver()` both get the wrapper, so no path stores a delta.
   `ArchiveSettings` does not change.

3. **The reader.** `AgentRuns::transcript(system, run, from_seq)` gives a stream of `TranscriptLine { seq, line }`, the
   raw line, each `seq` once and in order:
   - an absent run answers `None`; a run whose container was never made (refused, not started) gives an empty stream;
   - a run that has ended: the lines of `/out/transcript.jsonl` from the output store, every stored event whole (no
     `delta`, nothing cut), then the stream ends;
   - a running run on this node (its container's `pinned_to` is this node): the stored lines up to the store's
     `log_end`, then `follow_logs` from that cursor, so no line falls between the two (review B2, Q1 decided in the
     loop); a read error follows again from the last cursor it gave, as `follow_logs` asks; the stream ends when the
     follow ends with the container. One Docker stream per viewer, not per run: viewers are people, so few;
   - a running run on another node: the stored lines, then the store again every 2 seconds (the archiver's interval,
     longer while the archiver backs off) until the run's state says it ended, then as an ended run.

   Lines on stdout may be cut (`cut: true`, the runner's 15 KiB line cap); after the end the reader gives the whole
   events. It skips any `seq` at or below the last it gave, so the sources can overlap.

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

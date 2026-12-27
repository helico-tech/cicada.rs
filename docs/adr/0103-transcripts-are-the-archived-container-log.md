# 0103. Transcripts are the archived container log

Date: 2026-12-12

## Status

Proposed (`agent-transcripts`). Supersedes the `TranscriptStore` trait and its ready-made store, the follower and the
hub of [ADR 0097](0097-an-agent-sandbox.md) part 8; the rest of part 8 (the events, their `seq`, `delta` never stored, the stdout line cap) stays.
Amended by [ADR 0138](0138-the-log-of-a-container.md): the runtime says whether this node has the container, whatever
its pin, and a viewer past the 32 asks the container for new lines at each interval.

## Context

ADR 0097 planned a `TranscriptStore`, a follower on the run's node that appends to it about every half second and
feeds a live hub, and a viewer that reads the store and then the hub. The agent's stdout is already its container's
log, which the container actor and a `LogArchiver` keep in the output store with a cursor, under the key of the run's
`/out`. A hub that a viewer joins after it read the store loses the lines in between.

## Decision

- The stored transcript of a running run is its container's archived log, without `delta` events (an output-store
  wrapper drops them); after the run, `/out/transcript.jsonl`, which holds every stored event whole.
- A viewer on the run's node reads the store up to its cursor and then follows the container's log from that cursor, one
  follow per viewer, at most 32 per `AgentRuns` (one per host type on a node); there is no follower task and no hub. A
  viewer elsewhere, or past the 32, reads the store again at the archiver's interval.

- The agent can write `/out/transcript.jsonl`, so a reader bounds it (added 2026-12-24): a file over 32 MiB is not read,
  and the events come from the stored log, as for a run without the file. The answer says so:
  `Transcript::oversized_file` in Rust, and over HTTP one `notice` event without an `id` before those events. Of each
  line the reader looks only at `seq` and `kind`.

## Consequences

- No new store and no lines kept twice; a restart loses nothing, as the archiver's cursor is stored.
- Other nodes see an event within two intervals, the archiver's and the reader's (about 4 seconds by default, more
  while the archiver backs off), not about a second.
- Each viewer on the run's node holds a Docker log stream while it watches.

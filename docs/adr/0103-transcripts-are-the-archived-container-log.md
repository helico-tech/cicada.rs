# 0103. Transcripts are the archived container log

Date: 2026-12-12

## Status

Proposed (`agent-transcripts`). Supersedes the transcript store, follower and hub of [ADR 0097](0097-an-agent-sandbox.md)
part 8; the rest of part 8 (the events, their `seq`, `delta` never stored, the stdout line cap) stays.

## Context

ADR 0097 planned a `TranscriptStore`, a follower on the run's node that appends to it about every half second and
feeds a live hub, and a viewer that reads the store and then the hub. The agent's stdout is already its container's
log, which the container actor and a `LogArchiver` keep in the output store with a cursor, under the key of the run's
`/out`. A hub that a viewer joins after it read the store loses the lines in between.

## Decision

- The stored transcript of a running run is its container's archived log, without `delta` events (an output-store
  wrapper drops them); after the run, `/out/transcript.jsonl`, which holds every stored event whole.
- A viewer on the run's node reads the store up to its cursor and then follows the container's log from that cursor,
  one follow per viewer; there is no follower task and no hub. A viewer elsewhere reads the store again at the
  archiver's interval.

## Consequences

- No new store and no lines kept twice; a restart loses nothing, as the archiver's cursor is stored.
- Other nodes see an event after the archiver's interval (2 seconds by default, more while it backs off), not about a
  second.
- Each viewer on the run's node holds a Docker log stream while it watches.

# Proposal

## Why

People follow a run while it works. ADR 0097 wants an event on screen well under a second after the agent writes it
on the run's node, a stored transcript for late viewers and for other nodes, and never a transcript in actor state.

## What Changes

- The stored transcript is the agent container's log, which a `LogArchiver` keeps in the output store; it leaves the
  `delta` events out.
- A follower on the run's node follows the agent container's stdout with the call of `container-follow` and sends
  events to a live hub in memory.
- A reader gives a run's events from a `seq`: first from the store, then from the hub; a viewer on another node reads
  the store.
- The SSE route is split off into `agent-transcript-route`, after `projection-api` (2026-12-12).

## Decided

In the change loop on 2026-12-12, under the owner's standing yes: the archived log is the store, the follower and the
archiver are app tasks as the `LogArchiver` is, the store's latency is the archiver's interval (`design.md`).

## Findings to take

From the code review of `sandbox-runner` (2026-12-12), note 3: an event of a known kind with a field this version of
`cicada-sandbox` does not know parses as that kind and loses the field when encoded again. The follower stores each
stdout line as it came (after its `seq` check), not a re-encoded `AgentEvent`, so a newer image's fields survive an
older node.

From the code review of `agent-run` (2026-12-12), round 2 note 4: each read attempt of a run's end lists every file of
its `/out` (up to 1,000) to check the sizes, which on the object store reads each file's header; when this change
reads the transcript from the same store, list once per run and share the listing.

From the code review of `container-follow` (2026-12-12), in `cicada-containers`, as this change is the first user of
`follow_logs`: the Docker follow panics when read again after it ended, while the fake keeps returning the end
(`.fuse()` makes them alike); the cursor's `Counter` in `logs.rs` keeps an entry for every second with output for as
long as a follow runs; the rustdoc of `ErrorKind::Conflict` and `ErrorKind::Unsupported` does not name `follow_logs`;
the rustdoc of the fake's `fail_follows` says "every open follow" but skips an ended container's follow with unread
lines.

## Out of scope

- A push of events between nodes.
- A viewer UI.

## Order

After `sandbox-door-mcp`. Before `agent-transcript-route`.

## Impact

Crates: cicada-agents, cicada-containers.

A new route in the HTTP API. The docs handoff carries the route for the guide.

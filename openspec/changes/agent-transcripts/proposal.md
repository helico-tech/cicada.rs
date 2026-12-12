# Proposal

## Why

People follow a run while it works. ADR 0097 wants an event on screen well under a second after the agent writes it
on the run's node, a stored transcript for late viewers and for other nodes, and never a transcript in actor state.

## What Changes

- The stored transcript is the agent container's log, which the container actor and a `LogArchiver` keep in the
  output store; a wrapper of the store leaves the `delta` events out.
- A reader gives a run's events from a `seq`: after the end from `/out/transcript.jsonl`; while it runs, from the store
  and then, on the run's node, a follow of the container with the call of `container-follow`; elsewhere from the store.
- ADR 0103: where this departs from ADR 0097 part 8.
- The SSE route is split off into `agent-transcript-route`, after `projection-api` (2026-12-12).

## Decided

In the change loop on 2026-12-12, under the owner's standing yes: the archived log is the store, a follow per viewer
on the run's node instead of a hub, the store's latency elsewhere is the archiver's interval (`design.md`).

## Findings to take

From the code review of `sandbox-runner` (2026-12-12), note 3: an event of a known kind with a field this version of
`cicada-sandbox` does not know parses as that kind and loses the field when encoded again. The follower stores each
stdout line as it came (after its `seq` check), not a re-encoded `AgentEvent`, so a newer image's fields survive an
older node.

From the code review of `agent-run` (2026-12-12), round 2 note 4: each read attempt of a run's end lists every file of
its `/out` (up to 1,000) to check the sizes, which on the object store reads each file's header; when this change
reads the transcript from the same store, list once per run and share the listing.

The findings of `container-follow`'s code review moved to `container-follow-fixes` (2026-12-12).

## Out of scope

- A push of events between nodes.
- A viewer UI.

## Order

After `sandbox-door-mcp`. Before `agent-transcript-route`.

## Impact

Crates: cicada-agents.

New items in `cicada-agents` and ADR 0103. The docs handoff carries the reader and the archiver for the guide.

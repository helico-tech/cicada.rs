# Proposal

## Why

`agent-transcripts` gives a reader of a run's events in Rust. A screen in a browser needs it over HTTP, as a stream
that resumes, written as `GET /changes` writes its events; it was split off (2026-12-12, in the change loop).

## What Changes

- An SSE route that serves a run's events from a `seq`, with `AgentRuns::transcript` behind it.

## Decided

In the change loop on 2026-12-12, under the owner's standing yes (`design.md`): a router that the host merges, at `/agent-runs/{type}/{key}/transcript`; its auth is the host's, as for every route a host
merges (ADR 0087); events carry their `seq` so a page resumes.

## Out of scope

- A token check of host routes inside `cicada-app`.
- The route in `docs/openapi.json`: it is the host's.

## Order

After `agent-transcripts`. Before `agent-inputs`.

## Impact

Crates: cicada-agents.

A new router in `cicada-agents`, for the host to merge, and `axum` as its dependency. The docs handoff carries the route for the guide.

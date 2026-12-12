# Proposal

## Why

`agent-transcripts` gives a reader of a run's events in Rust. A screen in a browser needs it over HTTP, and the route
should look like `projection-api`'s, so it was split off (2026-12-12, in the change loop).

## What Changes

- An SSE route that serves a run's events from a `seq`, with `AgentRuns::transcript` behind it.

## To decide

- The route's path and its auth, alike to `projection-api`'s.

## Order

After `agent-transcripts`. Before `container-follow-fixes`.

## Impact

Crates: cicada-agents.

A new route in the HTTP API. The docs handoff carries the route for the guide.

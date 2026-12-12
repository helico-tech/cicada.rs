# Proposal

## Why

The agent sandbox (ADR 0097) shows a run's transcript within a second. The runner writes one event per line on the
agent container's stdout, and a follower on the node reads it. `logs_since` reads pages and is meant to be polled
every few seconds, as each read on Docker scans the log from the cursor's second. Factory's live view today copies the
whole transcript file out every 5 seconds (its ADR 0027).

## What Changes

- `ContainerRuntime` gains a call that follows a container's log as a stream of `LogLine`s from a cursor, until the
  container ends or the caller drops the stream. Each line carries the cursor after it, so a follower that restarts
  goes on from the last line it kept.
- `DockerRuntime` implements it with Docker's log follow; `FakeRuntime` with the lines a test adds.
- A line Docker split (over 16 KiB) stays split, as with `logs_since`.

## Decided

In `design.md`: a boxed `Stream`; it ends by itself after the last line; a line Docker split stays split, as the runner
of ADR 0097 keeps its lines under 16 KiB.

## Out of scope

- The follower, the hub and the transcript store: `agent-transcripts`.
- Any change to `logs_since` or the `LogArchiver`.

## Order

After `flow-keep`. Before `sandbox-events`.

## Impact

Crates: cicada-containers.

A new method of a public trait with a default that fails with `Unsupported`, so a host's own runtime compiles
unchanged: a minor release, nothing breaks. The containers
guide gets a section through the handoff.

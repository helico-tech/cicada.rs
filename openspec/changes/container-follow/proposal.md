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

## To decide

- The shape: a `Stream` in the trait, or a callback per line. My proposal: a boxed `Stream`.
- Whether the stream ends by itself when the container ends, or the caller watches `inspect`. My proposal: it ends by
  itself, after the last line.
- Lines over 16 KiB, which Docker splits: joined by the runtime, or left to the caller as `logs_since` does now.

## Out of scope

- The follower, the hub and the transcript store: `agent-transcripts`.
- Any change to `logs_since` or the `LogArchiver`.

## Order

After `flow-keep`. Before `sandbox-events`.

## Impact

Crates: cicada-containers.

A new required method of a public trait, so every host's own runtime must add it: a minor release. The containers
guide gets a section through the handoff.

# Proposal

## Why

The door needs an image of its own, with the CA certificates to check the upstream, and must listen only on the run's
network, where the run token is meant to work (ADR 0097, part 7). Split from `sandbox-door-container` after its design
review 4 (2026-12-12, in the change loop), so that change stays one behaviour: the run starting and stopping the door.

## What Changes

- An image target `door` in `images/agent/Dockerfile`.
- `cicada-sandbox door --listen` takes a host name, and binds every address it resolves to.

## Out of scope

Starting the door from a run, and building the image in the E2E suite (`sandbox-door-container`); the LLM settings
(`sandbox-door-catalog`).

## Order

After `sandbox-door-catalog`. Before `sandbox-door-container`.

## Impact

Crates: cicada-sandbox.

A new image target. The docs handoff carries the target for the operations guide.

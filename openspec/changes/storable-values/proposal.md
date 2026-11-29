# Proposal

## Why

Two Factory actors stalled when agent or repository text with a NUL character, or JSON nested deeper than the store
allows, reached their state or a payload. The container actor already replaces NUL in logs
(`cicada-containers/src/actor/text.rs`), and every user copies that. Factory suggested a public helper on 2026-11-29
(optional, low priority).

## What Changes

- A public helper that makes a string or a `serde_json::Value` storable: NUL replaced, depth checked (or cut) against
  the store's limits, so untrusted text can go into state and payloads safely.

To decide in the design: where it lives (`cicada::message` next to the limits); replace or refuse on depth; whether the
container actor's `text.rs` uses it.

## Out of scope

- Changing the store's limits.

## Order

After `reply-best-effort`. Before `container-start-reply-route`.

## Impact

Crates: cicada, cicada-containers.

A small public module and its tests; the container actor's `text.rs` if it moves. Docs handoff: the core guide's text on
message and state limits.

# Proposal

## Why

Two Factory actors had the same must-fix bug: they answered a `ReplyRoute` in the turn that also recorded their
result, so a caller that no longer existed rejected the whole commit, and the actor hung with its permit held. The fix
was a self-message that sends the answer in a turn of its own, as the permit pool's `Notify` does and as
`flow-request-target` does for a run's outcome. Factory suggested a library answer on 2026-11-29 (optional, low
priority).

## What Changes

- A way to send a reply that never blocks the sender's commit when the recipient is gone: for example a send option
  or `ReplyRoute::send_best_effort`, which drops a send to an absent recipient with a log line instead of rejecting
  the commit. Or, if that does not fit the core's guarantees, a documented pattern (a self-message) in the guide's
  reply section.

To decide in the design: whether the core can drop one send at commit without weakening its guarantees (an ADR if it
does); how the drop is observable; whether the guide sentence alone is enough.

## Out of scope

- Changing how ordinary sends to a missing actor behave.

## Order

After `config-error-redaction`. Before `storable-values`.

## Impact

Crates: cicada, cicada-actors.

Possibly the core's commit of sends (`crates/cicada/src/store`, `turn.rs`) and `ReplyRoute`; otherwise docs only.
Docs handoff: the actors guide's reply section.

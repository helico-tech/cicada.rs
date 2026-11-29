# Proposal

## Why

Two Factory actors had the same must-fix bug: they answered a `ReplyRoute` in the turn that also recorded their
result, so a caller that no longer existed rejected the whole commit, and the actor hung with its permit held. The fix
was a self-message that sends the answer in a turn of its own, as the permit pool's `Notify` does and as
`flow-request-target` does for a run's outcome. Factory suggested a library answer on 2026-11-29 (optional, low
priority).

## What Changes

- No core change: a send option that drops a send at commit would weaken G2 (a turn's effects commit together or not
  at all) and need an ADR, the private backend trait, both backends and the remote turn routes. A `send_detached`
  helper cannot name the target's self-message variant, which `cicada-actors` cannot know.
- The documented pattern instead: the target sends the reply from a self-message's turn, so a gone caller fails only
  that message (cause `commit`), visible in the outcomes and to watchers, and the target's own work commits. One
  rustdoc sentence on `ReplyRoute::send` points to it.
- Tests in `crates/cicada-actors/tests/reply_route.rs`, on virtual time with `TestActors`: the caller deleted before
  `Done` (`Done` commits, the self-message `SendReply` fails with cause `commit`, a later message is handled); the
  caller present (the reply arrives with the route's correlation id); and the contrast that a reply sent in `Done`'s
  own turn to a gone caller fails `Done`.

## Lane

Lane: fast

## Out of scope

- Changing how ordinary sends to a missing actor behave.

## Order

After `config-error-redaction`. Before `storable-values`.

## Impact

Crates: cicada-actors.

`ReplyRoute::send` rustdoc and a test in `crates/cicada-actors/tests/reply_route.rs`; no core change (design decision 1).
Docs handoff: the actors guide's reply section.

# Proposal

## Why

Factory (epic 0030) runs each agent run as a flow. The run must wait for a permit of `cicada.permits/agent-runs` before
it asks for a place. A flow takes replies only to its own requests, and the permit pool answers only an actor target
with a message type, so today a flow cannot hold a permit. Factory builds no actor of its own to relay (its ADR 0022).
The owner approved the ask on 2026-12-07 (F1, F2 A).

## What Changes

- `PermitsMsg::AcquireWithReply { request, reply: ReplyTo<PermitNotice> }` next to `Acquire`, and the checked helper
  `PermitsMsg::acquire_with(request)`, which returns the builder `step.request` takes:
  `step.request("permit", &pool, PermitsMsg::acquire_with(&id)?)`, then `step.wait`.
- A route gets exactly one answer: `granted` (with the grant), `refused`, or `cancelled`; never `queued` or an audit
  `check`. Its wait takes no deadline.
- **BREAKING**: a new notice kind `cancelled`: a `Cancel` that takes a route's waiting request out of the line answers
  it, so a cleanup can withdraw without a race.
- The pool watches the run of each route request and frees its permit, or its place in the line, when the run is
  deleted.
- **BREAKING**: `PermitHolder` and `WaitingRequest` gain `reply_request: Option<MessageId>`, and their `message_type`
  becomes `Option<String>`; the contract of `cicada.permits` changes.
- ADR 0091 covers this change and `placement-reply-route`, grouped with it (ADR 0083): one design, one builder.

## Out of scope

- A reply route for actors: they keep `Acquire` (`PermitNotice` has no type tag, so an actor `ReplyRoute` cannot work).
- `cancelled` for actor requests; any change to how actor requests are answered or freed.
- A `Step` helper for permits.

## Order

After `register-cleanup`. Before `placement-reply-route`.

## Impact

Crates: cicada-actors.

The wire contract of `cicada.permits` (a message variant, a notice kind, two state fields); ADR 0091; the actors guide
and the upgrade guide through the handoff.

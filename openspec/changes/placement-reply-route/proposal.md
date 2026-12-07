# Proposal

## Why

After its permit, Factory's agent run (a flow) asks `cicada.placement/docker` for a place on a node with Docker and
pins its jobs to the granted node. The placement pool answers only an actor target with a message type, so a flow
cannot hold a place today. The owner approved the ask on 2026-12-07 (F1, F2 A).

## What Changes

- `PlacementMsg::AskWithReply { holder, needs, reply: ReplyTo<PlacementAnswer> }` next to `Ask`, and the checked
  helper `PlacementMsg::ask_with(holder, needs)`, which returns the builder `step.request` takes.
- A route gets exactly one answer: `granted` (with the grant and the node), `refused` (with the reason), `cancelled`,
  or `gone` when its node is declared gone before it was told of its grant; never `queued`, and never `gone` after
  `granted`: the pool frees that place as today, and the run learns nothing.
- **BREAKING**: a new answer kind `cancelled`: a `Cancel` of a route's waiting ask answers it.
- **BREAKING**: `PlacementHolder`, `WaitingAsk` and the `TellGone` message gain `reply_request: Option<MessageId>`, and
  their `message_type` becomes `Option<String>`; the contract of `cicada.placement` changes.
- The pool already watches the target of each ask; for a route that is the run, so a deleted run frees what it holds.

Grouped with `permits-reply-route` (ADR 0083): its `design.md` and `tasks.md` cover this change, and ADR 0091 both.

## Out of scope

- A reply route for actors: they keep `Ask`.
- `cancelled` for actor asks; telling a route of `gone` after its `granted`.

## Order

After `permits-reply-route`. Before `flow-pinned-child`.

## Impact

Crates: cicada-actors.

The wire contract of `cicada.placement` (a message variant, an answer kind, two state fields, `TellGone`); the actors
guide and the upgrade guide through the handoff.

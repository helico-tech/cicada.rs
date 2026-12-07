# 0091. A flow as the caller of the permit and placement pools

Date: 2026-12-07

## Status

Accepted for `permits-reply-route` and `placement-reply-route`. Adds to [ADR 0058](0058-a-ready-made-permit-pool.md),
[ADR 0068](0068-asks-in-the-placement-pool.md) and [ADR 0085](0085-a-flow-as-the-caller-of-a-container-actor.md); no
guarantee changes.

## Context

Both pools answer an actor target in a message type its family takes. A flow run takes only `Reply` to its own
requests, and keeps only the first reply to each (ADR 0044). So a flow can hold neither a permit nor a place, and
Factory would write a relay actor per run. A pool also answers more than once (`queued`, then `granted`; an audit's
`check`; `gone`), which a run cannot take.

## Decision

- `PermitsMsg::AcquireWithReply { request, reply: ReplyTo<PermitNotice> }` and
  `PlacementMsg::AskWithReply { holder, needs, reply: ReplyTo<PlacementAnswer> }` sit next to `Acquire` and `Ask`,
  and act as them in every way not named here. `Acquire` and `Ask` stay as they are. The field is a `ReplyTo`, not a
  `ReplyRoute`, for ADR 0085's reasons: the payloads have no type tag, and widening the field later changes the
  contract hash again. Checked helpers (`acquire_with`, `ask_with`) return the builder `step.request` takes, so bad
  input fails in the flow; a request the pool refuses for good is never answered.
- A route gets exactly one answer: `granted` or `refused` in the request's commit, `granted` later from the line,
  `cancelled`, or (placement only) `gone` when its node is declared gone before it was told of its grant. It never
  gets `queued`, `check`, or `gone` after `granted`. A closed wait keeps no later reply, so the wait for the answer
  takes no deadline; to stop waiting, a flow sends `Cancel` and waits on the same request.
- A `Cancel` that takes a route's waiting request out of the line answers it `cancelled` in the Cancel's commit: the
  one notice outside an answer to a request that does not go through a `Notify` (ADR 0058), because the request leaves
  the books in that commit. A cleanup sends `Cancel` and waits on the main request for `cancelled` or `granted`, with
  no race.
- A holder or waiting entry keeps `replyRequest`, the id of the run's request message, with `to` as the run;
  `messageType` is then absent. An entry has exactly one of the two.
- For a route, a deleted run frees what it holds. This reverses ADR 0058, which keeps a deleted holder's permit
  because its outside work may still run, for routes only. A deleted run runs no cleanup, so nothing else would free
  its permit, and the placement pool already frees on deletion (ADR 0068). The permit pool watches the run of each
  route request; actor requests stay unwatched.

## Consequences

- A flow holds a permit and a place with `step.request` and one `step.wait` each, and releases them by grant from its
  main code or its cleanup.
- Work a deleted run started can outlive it (a container is left behind, ADR 0085). The pool can then grant past the
  work that still runs, until that work ends. Hosts delete a run only after its cleanup, or remove its container too.
- An operator's `Release` of a grant whose holder was not told yet leaves a route's wait open; operators cancel the
  run instead.
- The contracts of `cicada.permits` and `cicada.placement` change, and so do their hashes; nodes upgrade in one
  maintenance window. Rust code that builds a holder sets `message_type: Some(..)` and `reply_request: None`, and a
  match on a kind enum needs the `Cancelled` arm. It ships in 0.31.0.

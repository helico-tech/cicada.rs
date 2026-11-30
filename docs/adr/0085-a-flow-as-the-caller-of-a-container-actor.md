# 0085. A flow as the caller of a container actor

Date: 2026-11-29

## Status

Accepted for `container-start-reply-route`. Adds to [ADR 0057](0057-a-reconciled-container-actor.md) and
[ADR 0081](0081-a-flow-run-as-the-target-of-a-request.md); no guarantee changes.

## Context

The container actor sends its end as `{key, end}` to an actor target in a message type that the target's family takes.
A flow run takes only `Reply` for its requests, so Factory writes a small actor per container job only to pass the end
on. 0.27.0 gave flows `Step::request` with a reply route (ADR 0079, ADR 0081). The container actor can be such a target.

## Decision

- `ContainerMsg::StartWithReply { reply: ReplyTo<ContainerEnd> }` sits next to `Start`, and acts as `Start` in every
  other way. `Start` and its actor target stay as they are.
- The route is a `ReplyTo<ContainerEnd>`, not a `ReplyRoute`: `ContainerEnd` has no type tag, and actors keep `Start`.
  The reply is the `ContainerEnd` alone. Widening the field to `ReplyRoute` later changes the contract hash again
  (ADR 0079), a second break for every container job type.
- The state gains `reply: Option<ReplyTo<ContainerEnd>>`, absent as none. A state with both `target` and `reply` does
  not decode. No progress is read or sent for a route.
- One caller once a route is involved, as for a flow run. The first `StartWithReply` saves its route; the same route
  again only re-arms, and on an ended container sends the saved end again. Another route, a route after an actor
  `Start`, and a `Start` after a route fail for good and save nothing.
- The end goes through the route in the commit that records it, by `ReplyTo::send`. A send the registry refuses is
  saved as `undelivered`, as for a target; a store error fails the turn. The reply has no retry policy (ADR 0044).
- `cicada-containers` depends on `cicada-actors` for `ReplyTo`; no `Step` helper is added.

ADR 0081 keeps a run's outcome out of its end's commit, because a send to a missing actor rejects the whole commit.
This ADR does not, because a reply in a turn of its own would split ADR 0057's rule by caller. Hosts must therefore
keep the flow run until its container is removed: a run never comes back, so a reply to a deleted run rejects every
commit that records the end. Use `Target::child`; the flow then outlives the actor, and removes it with
`ContainerMsg::Remove`, also from `on_cancel`. A run deleted before that `Remove` deletes the child actor with it and
leaves the Docker container behind (ADR 0057).

## Consequences

- A flow owns a container job directly with `Step::request`; the per-job relay actors go.
- The contract hash of every container job type changes (a message variant, a state field). Owner types that take a
  `ContainerEnded` do not. Rust code adds a match arm and `reply: None` to state literals. It ships in 0.29.0.
- A deleted run blocks its container's end for good; the guide states the rule above.

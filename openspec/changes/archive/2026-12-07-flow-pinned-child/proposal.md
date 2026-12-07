# Proposal

## Why

Factory's agent run (a flow) gets a place on a node, then must run its Git fetch flow and its container job on that
node. A flow creates its targets with `Target::create` and `Target::child`, always unpinned, so the children can run on
any node. The core has the pin (`CreateOptions::pinned_to`, ADR 0052); a flow cannot pass it. The owner approved the
ask on 2026-12-07 (F1).

## What Changes

- `Target::pinned_to(self, node: NodeId) -> Self`: `Target::child(&job, &initial).pinned_to(node)` and the same for
  `Target::create`, for `step.send`, `step.request` and `step.request_flow`.
- The commit creates the target with `create_raw_with` or `create_child_raw_with` and
  `CreateOptions::new().pinned_to(node)`.
- The pin is not saved in the journal, as the initial state is not: replay creates nothing, and the flow state's
  contract stays the same.
- A pin on a target the send does not create is refused.

## Out of scope

- Pinning an actor that exists (a pin is fixed at the create, ADR 0052).
- Any other create option.

## Order

After `placement-reply-route`. Before `actor-last-turn`.

## Impact

Crates: cicada-actors.

Additive public API of `cicada-actors`; the actors guide through the handoff.

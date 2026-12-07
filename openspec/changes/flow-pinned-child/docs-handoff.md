# Docs handoff for flow-pinned-child

Version: 0.31.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`cicada-actors` gets `Target::pinned_to(self, node: NodeId) -> Self`. Chained after `Target::create` or
`Target::child`, it creates the target of `step.send`, `step.request` or `step.request_flow` pinned to that claim owner
(ADR 0052), in the commit that saves the entry: only a node or worker with that id runs the new actor's turns.

- The pin is not saved in the journal, as the initial state is not. Replay creates nothing and does not check it, so a
  pin added to a saved send later is neither used nor refused. The journal entry and the flow state's contract are
  unchanged.
- The core's create rules apply: an actor that exists keeps its own pin, or none; a child of the run that exists keeps
  its state and pin; one with another parent rejects the commit.
- `Target::existing(&actor).pinned_to(node)` is a misuse: the turn fails permanently with "`send` `<id>` pins a target
  it does not create" (or `request`), without effects or progress; the run stays in its phase (ADR 0080).
- A pin over 200 characters or with a NUL fails the turn permanently at the commit ("The pinnedTo is too long: …",
  "The pinnedTo contains a NUL character"), also when the target exists. `NodeId::new` refuses only a blank id.

Proved by `a_pinned_send_creates_its_target_pinned_and_replay_creates_nothing` (a pinned child, a pinned independent
actor, an unpinned child; no pin key in the entry; a replay after deleting the pinned actors creates nothing),
`a_pinned_create_of_an_existing_actor_keeps_its_pin` and
`a_pin_without_a_create_or_out_of_bounds_fails_for_good_without_effects` in `crates/cicada-actors/tests/flow.rs`;
`a_flow_request_pins_the_child_run_it_creates` in `crates/cicada-actors/tests/flow_request.rs`;
`a_pin_goes_in_the_outbox_and_needs_a_create` and the doctest of `Target::pinned_to` in
`crates/cicada-actors/src/flow.rs`.

## 1. Pin a flow's child to a placed node

**Where.** `docs/guide/actors.md`, `Sending to actors` under `Flows`, after the paragraph that ends "Existing actors
keep their state." (or after the send example block).
**Text.** A short paragraph, for example:

> From 0.31.0, chain `.pinned_to(node)` after `Target::create` or `Target::child` to create the target pinned to a
> node (pinned actors in the core guide, ADR 0052): only the node or worker with that id runs its turns. A run that got a node
> from a placement pool's grant pins its children there:

```rust
let node = NodeId::new(placed.node).map_err(HandlerError::permanent)?;
let job = Job(placed.job);
step.send("start", Target::child(&job, &NoState {}).pinned_to(node), JobMsg::Start).await?;
```

It is compiled from the doctest of `Target::pinned_to` in `crates/cicada-actors/src/flow.rs`; as a guide block it needs
the `Job`, `JobMsg`, `Placed` and `Flow` items around it as hidden lines, as in that doctest. The same works for
`step.request` and `step.request_flow`. The link to the pinned-actors section of the core guide should use its real
anchor.

**Caveats.** The pin is fixed at the create: an actor that exists keeps its own pin, or none, and a pin on
`Target::existing` fails the turn permanently. The pin is not in the journal and replay does not check it. A pin whose
owner never polls leaves the actor's messages waiting (no failover). A pin over 200 characters or with a NUL fails the
turn permanently, also when the target exists.

## 2. The table of send problems

**Where.** `docs/guide/actors.md`, `Sending to actors`, the table under "Enqueueing is not target success".
**Text.** Add to the first row ("Self-target, conversion/encoding error, …"): "a pin on a target the send does not
create". Add to the second row ("Unregistered type, …—even for an existing target"): "a pin over 200 characters or with
a NUL".

## 3. Known limitations

**Where.** `docs/architecture.md`, `Known limitations`, the sentence "The ready-made supervisor, flow and event
protocols cannot request pins for the actors they create (ADR 0052)."
**Text.** "The ready-made supervisor and event protocols cannot request pins for the actors they create (ADR 0052); a
flow can, with `Target::pinned_to`, from 0.31.0."
**Caveats.** ADR 0053's Consequences says the same of flows; it is accepted and stays as written (design decision 6:
no new ADR, nothing changes on the wire or in a guarantee).

## Blocking

None.

## Status

Ran `cargo test -p cicada-examples --test docs` (11 passed) and `--doc` (63 passed); `cargo test --workspace` with
PostgreSQL (4127 passed, 0 failed) includes the skill tests. No doctest, link, guarantee row or skill route breaks. The
text above is proposed; no protected prose is written yet.

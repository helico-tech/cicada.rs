# Docs handoff for container-start-reply-route

Version: 0.29.0 (BREAKING), released with `actor-system-trait` and the other changes of that batch. Refresh the
dependency pins of `docs/how-to/install.md` once it is published.

## What changed

- `ContainerMsg::StartWithReply { reply: ReplyTo<ContainerEnd> }` (`cicada-containers`): a flow starts a container
  actor with `Step::request`, and the actor sends the `ContainerEnd` alone through the route, as `FlowMsg::Reply`, in
  the commit that records the end. With an output store that is after the collection, so the end has `outputs`. It acts
  as `Start` in every other way: it moves the goal to run and arms a poll. `Start` and its actor target do not change.
- No progress for a route: the actor reads no progress file and sets no `CICADA_PROGRESS_FILE`.
- `ContainerState::reply: Option<ReplyTo<ContainerEnd>>` saves the route. Absent is none, so states saved by 0.28
  decode; a state with both `target` and `reply` does not decode.
- One caller once a route is involved (as for a flow run, ADR 0081): the first `StartWithReply` saves its route; the
  same route again only re-arms, and on an ended container sends the saved end again (the run keeps its first reply).
  A `StartWithReply` with another route or after a target `Start`, and a `Start` after a route, fail for good and save
  nothing. Their error says "one caller".
- A send the registry refuses (the run's type is not registered) is saved as `undelivered`, as for a target; a store
  error fails the turn. The reply carries the correlation id of the message that last armed the poll (today's rule) and
  has no retry policy (ADR 0044).
- A reply to a deleted run rejects every commit that records the end (ADR 0085). So hosts keep the run until its
  container is removed: create the container with `Target::child`, and send it `Remove` from the flow, also from
  `on_cancel`.
- `cicada-containers` now depends on `cicada-actors`; `cicada-actors` does not change, and no other library crate
  depends on `cicada-containers` (the dependency-tree check passes).
- BREAKING: the contract hash of every container job type changes (a message variant and a state field). Owner types
  that take a `ContainerEnded` do not change. Rust adds a `StartWithReply` arm to exhaustive matches on `ContainerMsg`
  and `reply: None` to `ContainerState` struct literals; `ContainerState::new` needs no change.

Proof: `crates/cicada-containers/tests/actor.rs`, the `test.caller` flow and its tests
(`a_flow_waits_for_its_child_container_and_gets_its_end`,
`with_a_store_the_reply_comes_once_after_the_collection_with_outputs`,
`a_stop_before_the_request_makes_nothing_and_the_wait_returns_stopped`,
`a_late_request_replies_at_once_and_the_same_route_sends_again`, `a_container_with_a_route_has_one_caller`,
`a_route_after_a_target_fails_and_the_end_goes_to_the_target_only`,
`a_route_to_an_unregistered_type_saves_undelivered_and_remove_still_removes`,
`the_reply_carries_the_correlation_id_of_the_last_arming_message`), the wire tests in the same file
(`the_messages_pass_their_samples`, `the_states_of_each_phase_and_the_end_payload_pass_their_samples`,
`the_contract_of_a_test_job_matches_its_fixture`) and
`actor::wire::tests::a_state_has_a_target_or_a_reply_route_not_both`.

## 1. A flow as the caller, in "Host and start"

**Where.** `docs/guide/containers.md`, `Host and start`, after the numbered list.

**Text.** From 0.29.0 a flow can run a container job itself, without an actor that passes the end on. Request the
container as the run's child with `ContainerMsg::StartWithReply`; the wait returns the `ContainerEnd`:

```rust
let job = Container::<Scan>::named(format!("{run}-scan"));
let scan = step.request("scan", Target::child(&job, &ContainerState::new(req)), |reply| {
    ContainerMsg::StartWithReply { reply }
}).await?;
let end: ContainerEnd = step.wait("scanned", &scan).await?;
step.send("remove", &job, ContainerMsg::Remove).await?;
```

The block is the design's example; the compiled form is the `Caller` flow of `crates/cicada-containers/tests/actor.rs`
(`impl Flow for Caller`). A guide doctest needs `cicada-actors` and `cicada-containers` with `testing` in
`cicada-examples` (check its `Cargo.toml`), with a hidden job and flow around the block.

**Caveats.** No progress is read for a route: use an actor target with `start_with_progress` for progress. The flow
and the job are hosted on the same node set as usual; the flow's type must be registered where the container actor
runs, or the end is saved as `undelivered`.

## 2. The end through a route, in "The end"

**Where.** `docs/guide/containers.md`, `The end`, after the first paragraph.

**Text.** With `StartWithReply`, the end goes through the flow's route instead of to a target, in the same commit, and
alone (no key: the flow knows which container it asked). A route the registry refuses is saved as `undelivered`, as
for a target. The reply carries the correlation id of the message that last armed the poll, as an end to a target
does, and has no retry policy. Sending the same route again to an ended container sends the saved end again; the run
keeps its first reply.

## 3. Rules for hosts: one caller, keep the run

**Where.** `docs/guide/containers.md`, `Rules for hosts`, as new items.

**Text.**
- A container has a target or a route, never both. Once a `StartWithReply` named a route, another route and a `Start`
  fail for good and change nothing; a `StartWithReply` after a target `Start` fails the same way.
- Keep the flow run until its container is removed. A reply to a deleted run rejects every commit that records the end,
  so the container's end is blocked for good. Create the container with `Target::child`; the run then outlives it, and
  the flow sends `ContainerMsg::Remove`, also from its `on_cancel`. A run deleted before that `Remove` deletes the child
  actor with it and leaves the Docker container behind (find it with the orphan watch).

## 4. A container as a request target, in the actors guide

**Where.** `docs/guide/actors.md`, the flow section on requests (`Step::request`), as one sentence and a link.

**Text.** A container actor is such a target from 0.29.0: request it with `ContainerMsg::StartWithReply` and wait for
its `ContainerEnd`; see the containers guide, `Host and start`.

## 5. The architecture row of cicada-containers

**Where.** `docs/architecture.md`, the `cicada-containers` row of the crate table.

**Text.** "On `cicada`, the reconciled container actor" becomes "On `cicada` and `cicada-actors`, the reconciled
container actor", and "goes to a target in the commit that records it" becomes "goes to a target, or through a flow's
reply route (ADR 0085), in the commit that records it". "no library crate depends on it" stays true.

## 6. Upgrade to 0.29.0

**Where.** `docs/how-to/upgrading.md`, a new section `Upgrade to 0.29.0`, in the style of 0.21.0 and 0.23.0, beside
what `actor-system-trait` adds there.

**Text.** **Version 0.29.0 changes container contracts.** `ContainerMsg` gains `StartWithReply` and the container
actor's state gains `reply`, so the contract hash of every container job type changes. A node requires the exact
registered hash, so for each such type follow `docs/operations.md`, "Changing a contract" (in the guide a link to
`../operations.md#changing-a-contract`): a versioned type name for new runs while old actors finish on old hosts, or a
maintenance window. Send `Remove` to a container actor before deleting it, or its container stays. Owner types
whose messages take a `ContainerEnded` do not change.

In Rust, add a `ContainerMsg::StartWithReply { .. }` arm to exhaustive matches on `ContainerMsg`, and `reply: None`
where you build a `ContainerState` by its fields; `ContainerState::new` needs no change.

**Caveats.** Do not roll back to 0.28 while a container actor has a route: a 0.28 node refuses the job type, because its contract hash differs,
and even with a matching contract its decoder would ignore the `reply` field, so the end would go nowhere. The store schema, the HTTP API, the ready-made actors' contracts and the guarantees do not change
with this change.

## Blocking

None. No guide block matches `ContainerMsg` or builds a `ContainerState` by its fields, and `docs/reference/contracts`
holds no container type.

## Status

Checks run on this branch: `cargo fmt --all --check`; `cargo clippy -p cicada-containers --all-targets --all-features
-- -D warnings`; `cargo test -p cicada-containers --all-features` (370 passed); `cargo test -p cicada-examples`
(doctests, docs and skill tests, all passed); `scripts/ci/dependency-trees.sh`; `openspec validate
container-start-reply-route --strict`. All prose above is proposed text; none is written yet.

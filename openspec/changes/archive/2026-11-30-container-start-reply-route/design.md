# Design

A flow cannot be the target of a container actor's end today. `Start` sends `{key, end}` as a message type the
target's family takes, and a flow run takes only `Reply` for its requests. So Factory writes a small actor per job
only to pass the end on. 0.27.0 gave flows `Step::request` targets with a reply route (ADR 0079, ADR 0081); this change
makes the container actor such a target. The picks are mine, under the owner's standing autonomy.

## Decisions

1. **A new message `ContainerMsg::StartWithReply { reply: ReplyTo<ContainerEnd> }`, next to `Start`.** It acts as
   `Start` in every other way: it moves the goal to run and arms a poll. `Start` and its actor target stay as they
   are. Not taken: replacing `to` and `messageType` (breaks every actor caller and drops progress and their own type
   names); an optional `reply` on `Start` (two optional sets of fields in one message, checked by hand).
2. **The route is a `ReplyTo<ContainerEnd>`, not a `ReplyRoute`.** The actor form of `ReplyRoute` sends its value as a
   message and needs a type-tagged value; `ContainerEnd` has no tag, and actors already have `Start` with more
   (progress, their own type name). A later change can widen the field to `ReplyRoute` (a saved `ReplyTo` decodes as
   its flow form), but that changes the contract hash again (ADR 0079): a second break for every job type. The reply
   is the `ContainerEnd` alone: the flow knows the key of the container it asked. Not taken:
   `ContainerEnded` (repeats the key), a new tagged reply enum (a type only the unused actor form needs).
3. **The state gains `reply: Option<ReplyTo<ContainerEnd>>`** beside `target`; absent is none, so every saved state
   still decodes. Decoding refuses a state with both. No progress is read or sent for a route: a run keeps one reply.
4. **One caller once a route is involved**, as for a flow run (ADR 0081). The first `StartWithReply` saves its route.
   The same route again only re-arms, and on an ended container sends the saved end again (the run keeps the first
   reply). `StartWithReply` with another route, or on a container whose first `Start` named an actor target, and a
   `Start` on a container with a route, fail for good and save nothing. Not taken: today's lenient rule of `Start`
   for routes. The second flow's wait stays open under either rule; the strict rule fails its message, so an operator
   sees it.
5. **The end goes through the route in the commit that records it**, by `ReplyTo::send`, where `record` and a late
   `StartWithReply` now call `deliver` (ADR 0057). A send the registry refuses (the run's type is not registered) is
   saved as `undelivered`, as for a target; a store error fails the turn. Correlation follows today's rule. The reply
   has no retry policy, as every flow reply (ADR 0044). Not taken: the reply in a turn of its own, as a run's outcome
   (ADR 0081): it would split ADR 0057's rule by caller. A run never comes back, so the rule is: keep the run until
   its container is removed, with `Target::child` (ADR 0085).
6. **No `Step` helper.** `Step::request` is generic over the target and the message, and the variant's field pins `T`:

   ```rust
   let job = Container::<Scan>::named(format!("{run}-scan"));
   let scan = step.request("scan", Target::child(&job, &ContainerState::new(req)), |reply| {
       ContainerMsg::StartWithReply { reply }
   }).await?;
   let end: ContainerEnd = step.wait("scanned", &scan).await?;
   step.send("remove", &job, ContainerMsg::Remove).await?;
   ```

   `request_flow` exists only because `FlowMsg`'s route is untyped. Not taken: `Step::request_container` (cicada-actors
   must not know cicada-containers); a feature-gated helper (no gain over the closure).
7. **`cicada-containers` depends on `cicada-actors`** for `ReplyTo`. Nothing depends on `cicada-containers`, so ADR
   0056 and the dependency-tree check hold; `cicada-actors` itself does not change. Not taken: a copy of the route's
   wire in `cicada-containers` (two encoders of one private `Reply` message); a feature for the dependency (it is light).
8. **The contract, BREAKING.** The message gains a variant and the state a field, so the contract hash of every
   container job type changes; owner types that take a `ContainerEnded` do not (the end is unchanged). Rust code
   adds an arm to exhaustive matches on `ContainerMsg` and `reply: None` to `ContainerState` literals. So this ships in
   the next minor, 0.29.0, after 0.28.1 is released, with `actor-system-trait`. Decisions 1 to 5 are in
   [ADR 0085](../../../docs/adr/0085-a-flow-as-the-caller-of-a-container-actor.md). The CHANGELOG names the break.

## Tests

In `crates/cicada-containers/tests/actor.rs`, on virtual time with `TestActors` and the fake runtime, with a test flow:

- A flow requests a child container with `Step::request`; it exits 0 with logs `done`; the wait returns that end.
- With a store, the reply comes when the collection ends, with `outputs`.
- `Stop` before `StartWithReply`: the wait returns `stopped`, and no container is made.
- `StartWithReply` to an ended container replies at once; the same route again sends again, the run keeps the first.
- Another route, an actor `Start` after a route and a route after an actor `Start` fail for good, state unchanged.
- A route to an unregistered type: the end is `undelivered`, and `Remove` still removes the container.
- The reply carries the correlation id of the message that last armed the poll.
- Wire: a state with `target` and `reply` is refused, one saved by 0.28 decodes, `StartWithReply` passes its message
  sample, and the contract fixture `tests/contracts/test.container.json` is regenerated with the new variant.

## Docs this breaks

None: no guide block matches `ContainerMsg` or builds a `ContainerState` by its fields, and `docs/reference/contracts`
holds no container type. The handoff asks for: the containers guide's "Host and start", "The end" and "Rules for
hosts" (a flow caller, one caller, `Remove` from the flow and its `on_cancel`, no progress for a route, and keep the
run until its container is removed, with `Target::child`, since a reply to a deleted run rejects the end); the actors
guide's flow section on requests (a container as a target); the architecture row of `cicada-containers` (the end goes
to a target or a flow's route; the actor now also uses `cicada-actors`); and the 0.29.0 upgrade note in the style of
0.21.0 and 0.23.0 (every container job type's contract changes; follow Changing a contract).

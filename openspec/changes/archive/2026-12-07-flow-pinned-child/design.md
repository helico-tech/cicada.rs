# Design

A flow pins the actor it creates to a node. The owner approved it on 2026-12-07 (F1); Factory agreed to the shape.

## Decisions

1. **`Target::pinned_to(self, node: NodeId) -> Self`**, on every `Target`, chained after `Target::create` or
   `Target::child`:

   ```rust
   let node = NodeId::new(answer.node.as_deref().unwrap_or_default())?;
   let job = step.request("job", Target::child(&job, &initial).pinned_to(node), |reply| JobMsg::start(reply)).await?;
   ```

   `step.send`, `step.request` and `step.request_flow` all take a `Target`, so all three get it at once. Not taken: a
   pin argument on `create`/`child` (breaks every caller); `CreateOptions` on the target (one field today, and the
   only option a flow needs).
2. **A pin needs a create.** `prepare` refuses a pinned target without a create, as a misuse, like a target without an
   address: "`send` `x` pins a target it does not create". A pin is fixed at the create (ADR 0052). Not taken: two
   target types (a type split for one check).
3. **Not saved.** The pin goes in the `Outbox` next to the initial state, and `apply` creates with `create_raw_with` or
   `create_child_raw_with` and `CreateOptions::new().pinned_to(node)`. Replay creates nothing, so it needs no pin. The
   journal entry and the flow state's contract stay the same. Not taken: a `pin` field on the entry (a wire change that
   replay never reads).
4. **Create rules unchanged.** An actor that exists keeps its own pin, or none, as with `create_with`. A child of the
   run that exists keeps its state and pin; one with another parent rejects the commit. `NodeId::new` refuses only a
   blank id. A pin over 200 characters or with a NUL is refused at the commit by `create_raw_with` or
   `create_child_raw_with` (`CreateOptions::check`): the turn fails permanently, also when the target exists. A store
   error retries, as for other creates.
5. **Replay does not check the pin.** Replay never runs `prepare`, so a pin added later to a saved send is neither
   used nor refused.
6. **Lifts a limit for flows.** `docs/architecture.md` ("Known limitations") and ADR 0053's Consequences say flows
   cannot request pins for the actors they create (ADR 0052). This change lifts that for flows; the supervisor and
   event protocols keep it. No new ADR: nothing changes on the wire or in a guarantee (owner, F1, 2026-12-07).

## Tests

Virtual-time tests with `TestActors`:

- A flow's `Target::child(..).pinned_to(node)` creates the child with `pinned_to == Some(node)` in its snapshot;
  `Target::create(..).pinned_to(node)` does the same for an independent actor; `request_flow` pins a child run.
- A replay after the commit creates nothing again, and the journal entry has no pin.
- `Target::existing(&a).pinned_to(node)` fails the turn permanently with the misuse message, without new actor
  effects or progress; the run stays in its phase (ADR 0080).
- A pin of 201 characters, or with a NUL, fails the turn permanently at the commit, also when the target exists.
- A pinned create of an actor that exists, unpinned, keeps it unpinned.
- An unpinned create is unchanged.

## Docs

No doctest, link, guarantee row or skill route breaks. The handoff asks for:

- one paragraph in the flows section of the actors guide: pin a child to the node of a placement answer;
- the "Known limitations" line of `docs/architecture.md` (flows cannot request pins): flows can now; the supervisor
  and event protocols still cannot.

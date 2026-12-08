# Design

Helpers for what every flow that uses a pool or a child flow writes by hand. Siblings grouped by ADR 0083: this design
covers `flow-pool-steps` (J3) and `flow-child-helpers` (J5), both approved by the owner on 2026-12-08, one builder,
crate `cicada-actors`. Each change has its own spec delta (`specs/flows`). They build on ADR 0091 and ADR 0081 and add
no behaviour to the runtime or the pools: each helper is a fixed sequence of the steps a flow can write today.

## flow-pool-steps

1. **Signatures.** `Step::take_permit(&mut self, id: &str, pool: &Permits) -> Result<PermitNotice, HandlerError>`,
   `Step::take_place(&mut self, id, pool: &Placement, needs) -> Result<PlacementAnswer, HandlerError>` (`needs` as in
   `ask_with`), `Step::release(&mut self, id) -> HandlerResult`, `Cleanup::give_back(&mut self, id) -> HandlerResult`.
2. **`take_*` returns the pool's one answer as is.** `granted` with its grant (and node for a place), `refused` (with
   its reason for a place), `cancelled`, or `gone` for a place. These are data to branch on, never an error; a route
   never gets `queued` or `check` (ADR 0091). The error is the usual `HandlerError`: a suspension, a runner refusal.
   Not taken: `Result<u64, PermitNotice>` (nested, and a place needs a pair or a new type); a new enum per pool (two
   public types for what `kind` already says).
3. **The request ID is the request's own message id.** `take_*` builds `AcquireWithReply { request:
   reply.request.to_string(), reply }` (`AskWithReply` with `holder` the same). The runner draws that id fresh
   (`MessageId::random()`, a UUID) for each new request entry and saves it in the entry, so it is unique per run
   instance and attempt, a new life at the same address included, and replay keeps it. The pool's state then shows
   the same value as `request` and `replyRequest`. Not taken: a UUID drawn in a step (one more entry and turn, as
   today's recipe); the step key `<run address>/<id>` (repeats in a new life, and may pass 200 characters). This
   choice and the suffixes of decision 5 are stored in saved journals: the rustdoc says they never change.
4. **Arguments.** `take_permit(id, &Permits)` only: a route has no holder argument (the run is the target), and the
   request ID is decision 3. `take_place` adds `needs`; bad needs return `HandlerError::permanent` before anything is
   sent, as today's `.map_err(HandlerError::permanent)`, so the main code fails and its cleanup runs.
5. **Step ids: `id` with fixed suffixes.** In the journal of the step that calls it: the request under `id`, the wait
   under `{id}:wait`, `release`'s send under `{id}:release`. In the cleanup journal, `give_back` uses `{id}:cancel`,
   `{id}:wait` and `{id}:release`. So `id` is at most 92 characters (100 minus `:release`); every helper checks it
   first and a longer or invalid one fails the turn for good, as any bad step id. The request under `id` keeps
   `main_request(id)` and ADR 0093's `FlowState::selected_reply::<PermitNotice>(id)` working; `at("{id}:wait")` is
   the time of the answer. The wait has no deadline (ADR 0091).
6. **From the journal alone.** The request entry `id` gives the pool (`to`, of type `cicada.permits` or
   `cicada.placement`) and the request's message id (`message`); the kept reply that the closed wait `{id}:wait`
   selected gives the answer, decoded as `PermitNotice` or `PlacementAnswer` by the pool's type. A `Release` names
   the ID of that answer (`notice.request`, `answer.holder`); the message id is used only for the `Cancel` of an open
   ask, which has no answer yet. So a request written by hand under the same `id` with its own ID is not released
   under a wrong one. Both helpers pair only with a `take_*` step of the same `id`, and the rustdoc says so. The
   journal and the kept first reply never change, so every replay decides the same. The sends go to `to` by address,
   through a private path in the `flow` module (the outbox already takes an address); put the helpers in a child
   module of `flow` (e.g. `flow/pools.rs`) so they reach the journal.
7. **`release(id)`** sends `Release` with the answer's ID and grant under `{id}:release` when the answer was
   `granted`, and saves nothing otherwise, so a flow can call it on every path. An `id` without a request to a pool
   and its closed `{id}:wait` in the caller's own journal fails the turn for good: a code bug, such as
   `cleanup.release` for a main take (use `give_back`). A second `release(id)` repeats the step id and fails for good.
8. **`give_back(id)`, by the main journal:**
   - no main entry `id` (cancelled before the take) or a main `{id}:release` entry: nothing;
   - `MainReply::Replied(granted)`: `Release` under `{id}:release`; `refused`, `cancelled`, `gone`: nothing;
   - `MainReply::Open` (the wait not saved, open, or a reply kept early): `Cancel` with the message id under
     `{id}:cancel`, then a wait without a deadline on the main request under `{id}:wait`; it ends `cancelled`, or
     with a reply kept already or a grant that crossed the cancel; `granted` then `Release` with the answer's ID;
   - `MainReply::Closed`: cannot happen for a take (one wait, no deadline); nothing.
   An entry `id` that is no request to a pool fails the turn for good. It returns `Ok(())` in every case above.

## flow-child-helpers

9. **`FlowOutcome::run(&self) -> &ActorAddress`.** Every variant carries `run` already (ADR 0081): a plain accessor,
   no contract change.
10. **`FlowRun::start_child_in<A: Actor>(&self, turn: &mut Turn<A>, input) -> Result<MessageId, TurnError>`**: a
    `create_child` with `initial(input)` and a `FlowMsg::start` with `ReplyRoute::actor(turn.self_address())`, both
    committed with the turn; it returns the `Start`'s id, as `start_in` returns the `Continue`'s. The route has no
    correlation id and a turn's send sets none, so the outcome comes without one: the actor tells runs apart with
    `outcome.run()`. Repeating is safe: the child keeps its state, the same route only re-arms. The actor's family
    must hold the three outcome variants, checked when the outcome is sent. Not taken: a correlation argument
    (`FlowMsg::start` stays for that); a watch of the child (one of Factory's four sites; `turn.watch` is one line).
11. **`Cleanup::cancel_flow::<O>(&mut self, id: &str, timeout: Duration) ->
    Result<Option<Waited<FlowOutcome<O>>>, HandlerError>`**, `id` the main request of `request_flow`, at most 93
    characters (100 minus `:cancel`; the pool helpers allow 92). A main entry `id` that is no request, or whose send
    did not create its target as a child (`create: child`), fails the turn for good as misuse: a run created with
    `Target::create` may have another caller, which it is not this flow's to cancel.
    - no main entry `id`: `None`, nothing sent (no run was asked for);
    - `MainReply::Replied(outcome)`: `Some(Received(outcome))`, nothing sent: the run ended. This includes a first
      wait's loser whose outcome came before that wait closed;
    - `MainReply::Open`: `FlowMsg::Cancel` to the entry's `to` under `{id}:cancel`, then `wait_timeout` on the main
      request under `{id}:wait`: `Some(Received(outcome))`, any of the three outcomes (a run that ended first ignores
      the `Cancel`), or `Some(TimedOut)`;
    - `MainReply::Closed` (the main wait timed out, or lost a first join): `Cancel` sent, then `Some(TimedOut)`: the
      cleanup cannot wait on that request, and a second `Start` would fail for good.
    It is sugar over today's cancellation. A parent's `Cancel` stops no child. Deleting the parent deletes a
    `Target::child` run at once, and a deleted run runs no cleanup. With `cancel_flow`, the child's own `Cancel` runs
    its cleanup, and its outcome closes the parent's cleanup wait, as ADR 0044 and 0081 already allow. On timeout
    the child goes on; its late outcome is dropped, which is harmless (unlike a pool grant). A child deleted by hand
    makes the `Cancel`'s commit fail, as any send to a missing actor. The rustdoc says the suffixes never change, as
    in decision 3. Not taken: `Option<FlowOutcome<O>>` (cannot tell "no run" from a timeout); a `Request` argument
    (the helper then cannot see "no run"); `::<F: Flow>` (the approved shape names the output).

## Contracts and ADR

No wire format, state, message, guarantee or contract changes: no hash changes, no ADR. `docs/reference/contracts`,
`docs/openapi.json` and `docs/reference/cli.md` stay. ADR 0092 and 0093 stay the only contract break of 0.32.0.

## Tests

Virtual time, `TestActors`. New test flows next to `Agent` (`tests/permits.rs`) and `Seeker` (`tests/placement.rs`);
those two keep the hand-written recipe, as they drive the protocol with known request IDs.

- `take_permit`: granted in one wait (the holder's `request` is the request's message id); refused with the queue
  full. `take_place`: granted with its node; refused with its reason; bad needs fail the run before a send. An `id`
  of 93 characters fails for good with nothing sent. A new life at the same address uses another request ID.
- `release`: frees the permit and the next run is granted; after a refusal it saves nothing; with no take it fails.
  `release` and `give_back` name the answer's ID in `Release` (a run whose answer names another ID: that one).
- `give_back`: cancelled while queued (nothing released); a grant that crossed the cancel is released; held when
  cancelled (released, no `Cancel`); released already by the main code, or cancelled before the take: nothing sent;
  a place answered `gone`: nothing.
- `start_child_in`: the run is the actor's child and the outcome reaches the actor with `run()` its address.
- `cancel_flow`: a running child ends `FlowCancelled`; a slow child cleanup gives `TimedOut`; the main code saw
  `FlowDone` (nothing sent); a first wait's loser whose outcome came early (nothing sent); no request (`None`); a
  timed-out main wait (`Cancel` sent, `TimedOut`); a run made with `Target::create`, or an `id` of 94 characters,
  fails for good with nothing sent.
- `FlowOutcome::run` for each variant (unit test).

## Docs

No doctest, link, guarantee row or skill route breaks: nothing is removed or renamed. The actors guide's three recipe
blocks (permit pool "From a flow": the take and the cleanup; placement pool "From a flow": the ask) keep compiling but
become stale. The guide line that points to "the rustdoc of `PermitsMsg::acquire_with`" and the flow `Agent` becomes
stale too (the file link stays valid). The builder rewrites the rustdoc of `acquire_with` and `ask_with` to point
flows to `take_*`, and writes the new methods' rustdoc. The handoff asks for:

- permit pool, **From a flow**: the blocks become `take_permit` with `release` in main code and `give_back` in the
  cleanup; no `fresh_id` step; the answer kinds; the step ids and the 92-character limit; the request ID is the
  request's message id; `release` and `give_back` pair only with a `take_*` step of the same `id`; `acquire_with`
  stays for code that needs its own ID; the cautions stay; point to the new
  test flow. Code moved from the recipe to the helpers changes its step ids: drain running runs or use a new type
  name. With ADR 0093, `state.selected_reply::<PermitNotice>(id)` and `state.at("{id}:wait")` read the answer and
  its time;
- placement pool, **From a flow**: `take_place`, and `give_back` in place of the cleanup sentence;
- Flows, the start paragraph and **Waiting for another run**: `start_child_in` for an actor caller (child, the actor
  as route, no correlation id) and `outcome.run()`;
- **Cleaning up after a cancel**: a parent's `Cancel` stops no child; `cancel_flow` and its three results, for a
  child of the run only, with an `id` of at most 93 characters.

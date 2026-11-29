# Docs handoff for flow-request-target

Version: 0.27.0, released together with `flow-ends`. Refresh the dependency pins of `docs/how-to/install.md` once it is
published.

## What changed

A flow run can be the target of a request (ADR 0081): a flow or an actor starts it with a reply route and gets one
outcome when the run ends.

- `FlowMsg::Start { reply }` starts a run and saves its reply route. The field is a
  `ReplyRoute<FlowOutcome<serde_json::Value>>`: the wire of `ReplyRoute` is the same for every output type.
  `FlowMsg::start(route)` builds it from a typed `ReplyTo<FlowOutcome<O>>` or `ReplyRoute<FlowOutcome<O>>`.
- A run has one caller. The first route is saved in `FlowState::reply`; an actor route without a correlation id is saved
  with the `Start`'s correlation id. A later `Start` with the same route only restarts the run; one with another route
  fails for good (its message ends `failed`, the saved route stays).
- On a running or cancelling run, `Start` acts as a host `Continue`: it cancels the armed `Continue` and arms a fresh
  one. On a done, cancelled or failed run without a route, it saves the route and sends the outcome in that turn.
- `FlowOutcome<O>` is tagged by `type`: `{"type": "FlowDone", "run": "<run address>", "output": …}`,
  `{"type": "FlowCancelled", "run": …}`, `{"type": "FlowFailed", "run": …, "reason": "…"}`.
- The outcome is sent in a turn of its own. The turn that ends a run with a route arms a `Continue`; that one, or any
  later `Continue` while the outcome is not sent, sends it, sets `FlowState::replied` and clears `armed`. If the send
  fails (for example the caller was deleted), only that message fails: the run stays ended, watchers are told as for
  any message, and a later public `Continue` sends the outcome again. A run without a route sends nothing.
- `Step::request_flow::<F>(id, target)` sends the `Start` as a request and returns a
  `Request<FlowOutcome<F::Output>>`, so the outcome type is checked by the compiler. The target is
  `Target::child(&run, &FlowState::new(input))` (or `Target::create`): the run and its `Start` commit with the request
  entry. `FlowState::new` needs no `<_>` here, as the target's type pins the output.
- An actor caller creates the run and sends `FlowMsg::start(ReplyRoute::actor(me).correlation(id))` in one turn. Its
  message family holds `FlowDone { run, output }`, `FlowCancelled { run }` and `FlowFailed { run, reason }`.
- `FlowState` gains `reply` and `replied`, left out of the JSON when `None` and `false`. An ended run may now have one
  armed `Continue`: the outcome's. Every flow type's contract changes again, in the same version as `flow-ends`.
- When the main code and then the cleanup fail, the main reason is cut first, so the `; cleanup: …` part of the
  1,000-character reason stays visible.

Proof: `crates/cicada-actors/tests/flow_request.rs` (a flow caller's done, failed and cancelled outcomes, an actor
caller with its correlation id, a second caller, a late start, a deleted caller, a purged outcome sent again, a 60-level
output, a run without a route, and the outcome variants decoded as a caller's family);
`a_route_is_replied_once_and_an_ended_run_is_armed_only_for_its_outcome` and
`a_joined_reason_cuts_the_main_reason_first` in `crates/cicada-actors/src/flow.rs`. The rustdoc of
`Step::request_flow` shows a flow caller (`Delivery` waiting for `delivery.verify`); the rustdoc of `FlowMsg::start`
shows an actor route.

## 1. Starting a run and waiting for its outcome

**Where.** `docs/guide/actors.md`, `Flows`, a new subsection after `Requests and reply waits` (or after
`How a run ends`), for example `Waiting for another run`.

**Text.** A reusable flow can be started and awaited by flows and by actors. From a flow, call
`step.request_flow::<F>(id, Target::child(&run, &FlowState::new(input)))` and wait for the returned request like any
other: the wait returns a `FlowOutcome<F::Output>`, and the code matches `FlowDone { output, .. }`,
`FlowCancelled { .. }` and `FlowFailed { reason, .. }`. The child run and its `Start` commit with the request entry,
and deleting the caller deletes the child. From an actor, create the run (with `turn.create`, or as a child) and send
`FlowMsg::start(ReplyRoute::actor(turn.self_address().clone()).correlation(id))` in the same turn; the actor's message
family holds the three outcome variants with the same names and fields, and the outcome message carries the route's
correlation id. A Rust block can follow the rustdoc of `Step::request_flow` (flow caller) and `CallerActor` in
`crates/cicada-actors/tests/flow_request.rs` (actor caller); no file of `examples/` has it yet.

**Caveats.**
- A run has one caller: a second `Start` with another route fails for good. Start one run per caller.
- The outcome is sent after the end, in a turn of its own. A run that ends while its actor caller does not exist fails
  that outcome message only; a public `Continue` to the run sends it again.
- A run started by a host `Continue` sends no outcome. A late `Start` to an ended run that has no route gets the
  outcome at once.
- The output must be at most 60 levels deep (it was already, since `flow-ends`): the outcome wraps it.
- `Start` is refused by hosts and workers of 0.26 or earlier: upgrade every node of the flow type first.

## 2. Flow rules and control table

**Where.** `docs/guide/actors.md`, `Flows`, the `Concern | Rule` table, row `Completion`; the control table of
`Cancelling a run`, row `FlowMsg::Continue`; and the paragraph "A cancelled run is terminal…".

**Text.**
- Completion: "Done, cancelled and failed runs ignore all flow messages, except that a run started with a reply route
  sends its outcome once; cancelling runs ignore Cancel. …"
- Control table: add a row `FlowMsg::Start { reply }`: "Starts like Continue and saves the caller's route; the outcome
  goes there when the run ends". In the `FlowMsg::Continue` row: "does nothing to done, cancelled or failed runs, except
  sending an outcome that is not sent yet".

**Caveats.** None.

## 3. The design guide on requests

**Where.** `docs/guide/design.md`, the paragraph that starts "A port used by both flows and actors can own one request
message with a `ReplyRoute<PortReply>` field".

**Text.** Add: a reusable flow is a request target too. Its port is `FlowMsg::Start { reply }`: a flow caller uses
`step.request_flow`, an actor caller sends `FlowMsg::start` with an actor route, and both get one `FlowOutcome` per run.
Use it when a job with fixed steps is started by several callers and each waits for its result; one run serves one
caller.

**Caveats.** None.

## 4. Architecture

**Where.** `docs/architecture.md`, the `cicada-actors` row, the durable flows part ("done, cancelled and failed runs
ignore `Continue`, `Reply` and `Cancel`").

**Text.** Add after it: "except the outcome: a `Start` saves its caller's reply route (one caller per run) and acts as
a public `Continue`; the turn that ends a run with a route arms a `Continue`, and that or any later `Continue` sends
the `FlowOutcome` (`FlowDone`, `FlowCancelled` or `FlowFailed`) in a turn of its own, so a failed send leaves the run
ended (ADR 0081)". In the state list, add "the caller's reply route".

**Caveats.** None.

## 5. Upgrade note

**Where.** `docs/how-to/upgrading.md`, `Upgrade to 0.27.0`.

**Text.** Add ADR 0081 next to ADR 0080 in the first line, and:
- An exhaustive `match` on `FlowMsg` needs a `Start` arm.
- `FlowState` literals need `reply` and `replied`, or `..FlowState::<_>::new(input)`.
- The contract change of `flow-ends` includes `Start`, `reply` and `replied`: flow contracts break once.
- Upgrade every host and worker of a flow type before any caller sends `Start`: an older node refuses it.

**Caveats.** None.

## Blocking

None. No doctest, link, guarantee row or skill route fails.

## Status

Sections 1 to 5 are proposed text; none is written yet, and nothing blocks. On this branch (on `main` at 4989dd42):
`cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` pass; `cargo test --workspace`
with PostgreSQL: 3820 passed, 0 failed; `cargo test -p cicada-examples --doc` 53 passed, `--test docs` 11 passed,
`--test skill` 18 passed; `openspec validate flow-request-target --strict` is valid.

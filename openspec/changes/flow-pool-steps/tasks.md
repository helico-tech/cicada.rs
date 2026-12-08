# Tasks

Normal lane. Version: 0.32.0. Grouped (ADR 0083): these tasks build `flow-pool-steps` and `flow-child-helpers`.
Follow `design.md`; the specs are `specs/flows` here and `../flow-child-helpers/specs/flows`. No ADR: no contract
changes. From Factory's asks of 2026-12-08 (owner: J3, J5). Build on `flow-step-attempt` and `flow-journal-time`.

- [x] 1. **The take steps.** Decisions 1 to 5 in a child module of `flow` (e.g.
  `crates/cicada-actors/src/flow/pools.rs`): `Step::take_permit(id, &Permits)` and `Step::take_place(id, &Placement,
  needs)`, a request under `id` whose pool request ID or holder id is the request's message id (`reply.request`), and a
  wait without a deadline under `{id}:wait`; the `id` check (at most 92 characters) before anything; bad needs as
  `HandlerError::permanent` before anything is sent. Rustdoc with an example of each: the answer kinds, no deadline, and
  that the suffixes and the request ID choice are stored in saved journals and never change. Point the rustdoc of
  `PermitsMsg::acquire_with` and `PlacementMsg::ask_with` to `take_*` for flows. Verify: `cargo test -p cicada-actors
  --test permits` and `--test placement` with new test flows next to `Agent` and `Seeker` (those two keep the
  hand-written recipe), virtual time (`#[tokio::test(start_paused = true)]`, `TestActors`): granted in one wait with the
  holder's `request` equal to the request's message id; refused with the queue full; a place granted with its node;
  refused with its reason; 33 needs end the main code as failed with nothing sent; an `id` of 93 characters fails the
  turn for good with nothing sent; a run deleted and created again at the same address takes with another request ID.
- [x] 2. **Giving back.** Decisions 6 to 8: `Step::release(id)` and `Cleanup::give_back(id)`, from the journal alone,
  the pool from the request entry's `to`, a `Release` with the ID and grant of the answer (`notice.request`,
  `answer.holder`), the message id only for the `Cancel` of an open ask; the sends by address through a private path in
  `flow`. Rustdoc: both pair only with a `take_*` step of the same `id`, the step ids they save, and every case of
  `give_back`. Verify: `cargo test -p cicada-actors --test permits` and `--test placement` with virtual-time tests
  (`TestActors`): `release` frees the permit and the next run is granted; after a refusal it saves nothing; with no take
  it fails for good; `give_back` when cancelled while queued (nothing released), with a grant that crossed the cancel
  (released), when holding a place (released, no `Cancel`), after the main code released, before the take, and after a
  `gone` place (nothing sent each time).
- [x] 3. **An outcome's run and a child start.** Decisions 9 and 10 in `crates/cicada-actors/src/flow.rs`:
  `FlowOutcome::run(&self) -> &ActorAddress`, and `FlowRun::start_child_in(turn, input) -> Result<MessageId, TurnError>`
  (`create_child` with `initial(input)`, `FlowMsg::start` with the turn's actor as the route, no correlation id).
  Rustdoc with an example of each; `start_in`'s rustdoc names `start_child_in`. Verify: `cargo test -p cicada-actors
  --lib flow` with a unit test of `run()` for each variant, and `cargo test -p cicada-actors --test flow_request` with a
  virtual-time test (`TestActors`): an actor starts a run with `start_child_in`, the run is its child, the actor
  receives `FlowDone` whose `run()` is the run's address, and deleting the actor deletes the run.
- [ ] 4. **Cancelling a child.** Decision 11: `Cleanup::cancel_flow::<O>(id, timeout)`, the `id` check (at most 93
  characters), the misuse check (a main request whose send did not create a child), and every case of `main_reply`.
  Rustdoc: the results, child runs only, the suffixes never change, a child deleted by hand fails the `Cancel`'s commit.
  Verify: `cargo test -p cicada-actors --test flow_request` with virtual-time tests (`TestActors`): a running child ends
  `FlowCancelled` and `cancel_flow` returns it; a child whose cleanup outlasts the timeout gives `TimedOut`; the main
  code saw `FlowDone` (nothing sent); a first wait's loser whose outcome came early (nothing sent); cancelled before the
  request (`None`, nothing sent); a timed-out main wait (`Cancel` sent, `TimedOut`); a request made with
  `Target::create`, and an `id` of 94 characters, fail the turn for good with nothing sent.
- [ ] 5. **Changelog and handoffs.** Lines under `### Added` of `## 0.32.0 — unreleased` in `CHANGELOG.md` (see
  builder.md, Version): `Step::take_permit`, `Step::take_place`, `Step::release` and `Cleanup::give_back`; and
  `FlowRun::start_child_in`, `Cleanup::cancel_flow` and `FlowOutcome::run`, each naming its tests. A `docs-handoff.md`
  in each change folder (template in `.claude/skills/change-loop/builder.md`) from the design's Docs section. The
  `flow-pool-steps` one names the three stale recipe blocks of `docs/guide/actors.md` for the docs session: under
  `Permit pool`, **From a flow**, the take block and the cleanup block; under `Placement pool`, **From a flow**, the ask
  block; and the line that points to the rustdoc of `PermitsMsg::acquire_with` and the flow `Agent`. The
  `flow-child-helpers` one names `Flows` (the start paragraph), `Waiting for another run` and `Cleaning up after a
  cancel`. No edit to `README.md`, `AGENTS.md` or the guides. Verify: `cargo test -p cicada-examples --test docs`.
- [ ] 6. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy --workspace --all-targets`;
  `cargo test -p cicada-actors --all-features`; `cargo test -p cicada-examples --doc`; `cargo test --workspace`;
  `openspec validate flow-pool-steps --strict`; `openspec validate flow-child-helpers --strict`; commit.

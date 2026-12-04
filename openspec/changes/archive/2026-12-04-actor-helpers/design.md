# Design

Six additive helpers in `cicada-actors`, from the Factory investigation (2026-12-04). The owner chose them (H1, H2);
the shapes are my picks. Siblings grouped by ADR 0083: same crate, small, one builder.

## Decisions

1. **`Step::address(&self) -> &ActorAddress`**: the private field, read-only. Works in a cleanup through `Deref`. Not
   `Step::run` (the step function has that name). Replaces parsing the idempotency key (`<run>/<id>`).
2. **`FlowRun::<F>::initial(input: F::Input) -> FlowState<F::Input, F::Output>`** closes the type hole: `turn.create`
   takes any state, so `FlowState::<_, Wrong>` compiles today. **`run.start(&self, api: &dyn ActorApi, input)`**
   (async) creates the run with `initial(input)` and sends `FlowMsg::Continue`; it returns whether the run was created.
   **`run.start_in(&self, turn, input) -> Result<MessageId, TurnError>`** does the same in a turn, as an independent
   run (`create`, not `create_child`: a run outlives the actor that starts it), and returns the id of the `Continue`;
   a turn cannot tell whether the create found the run. Both are safe to repeat: create keeps an existing run, and an
   ended run ignores `Continue`. The rustdoc says that a `Continue` to a running run re-arms it and restarts its count
   of failed attempts, so a host that calls `start` at every boot in a crash loop restarts that count each time; and
   that `FlowMsg::start(route)` is the other start, with a reply route. Not taken: a free function (the ref names the run); a client form (an `ActorClient` is
   not an `ActorApi`; `initial` covers its type hole).
3. **`Cleanup::failure(&self) -> Option<&str>`**: the run's `failure` when the main code failed for good, `None` when
   the run was cancelled. The runner sets `failure` before the cleanup starts; the cleanup's `Step` gets a copy.
4. **`FlowState::outcome(&self, run: &ActorAddress) -> Option<FlowOutcome<&O>>`**: `None` while running or
   cancelling; else the outcome `send_outcome` builds, borrowing the typed output, so `Flow::Output` needs no `Clone`
   bound (adding one would break hosts). `send_outcome` uses it and serializes it, so the two cannot drift. A client
   reads the state and calls it.
5. **`Scheduler::ensure(&self, api: &dyn ActorApi, state: SchedulerState) -> Result<bool, ActorApiError>`**: create
   with `state`; when it existed, send `Update` with its schedule, target, message and retry, so a changed config takes
   effect; a state without a retry policy sends a policy of one attempt, as `Update` documents for turning retries
   off (`retry: None` in `Update` keeps the old policy). Then `Start`. Returns whether it was created. Safe to repeat.
   The rustdoc says to build `state` with `SchedulerState::new`: only its configuration is used for an existing
   scheduler. Not taken: updating the schedule only (Factory's copy keeps an old target or message).
6. **`DeadLetters::ensure(&self, api: &dyn ActorApi) -> Result<bool, ActorApiError>`**: create this dead-letters actor
   (of any name) with `DeadLettersState::default()`, then watch `WatchTarget::Every` from it. Both calls keep what
   exists.
7. **Errors** are `ActorApiError`, as the calls they make; a state that does not encode is `Invalid`.

## Tests

Unit and virtual-time tests in `cicada-actors` (`TestActors`): `address()` equals the run's address in main code and
in a cleanup; `initial` builds the typed state; `start` twice creates once and the run ends once; `start_in` from a
test actor's turn; `failure()` is `None` after a cancel and the reason after a failure for good; `outcome` for each
status equals the outcome a reply carries; `Scheduler::ensure` creates and starts, and on an existing scheduler with
another target updates it (the next `Run` goes to the new target), and a state without retry turns an old policy off; `DeadLetters::ensure` twice keeps one actor and one
watch, and a failure reaches it.

## Docs this breaks

None. The handoff asks the actors guide to use `FlowRun::start` / `initial` in its flow section, `Step::address`,
`Cleanup::failure` in the cleanup part, `FlowState::outcome` for clients, and to replace the scheduler and dead-letters
recipes with `ensure`.

## Review

Design review 1: not yet. Taken: `outcome` borrows the output (no `Clone` bound); `ensure` sends a one-attempt policy
for no retry; `start_in` creates an independent run and returns the `Continue`'s id; rustdoc on re-arming and on the
two starts; `ensure` documented with `SchedulerState::new`; dead letters of any name; `Cleanup::failure` in the
flow-cancellation spec.

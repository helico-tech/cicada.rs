# Design

A step that finds or creates something in another system must know when the delivery running it may have run this
point before without a commit. The owner approved the ask on 2026-12-08 (J9). A false "yes" only costs the step a
slower path; a false "no" lets it create a second note. So the answer must never be "no" when the point may have run.
[ADR 0092](../../../docs/adr/0092-a-flow-step-knows-it-may-have-run.md) records the promise and the contract break.

## What the runtime knows

Only the armed `Continue` runs flow code. A turn that does not commit leaves the state as it was, `armed` included.
Every execution of one state reaches the same first new point. So a point runs again in two ways:

1. **The same message is claimed again**: a retryable error (or panic, or a cut-off turn) retried by `Flow::retry`, a
   lost claim (the node died, the lease ran out, the commit did not get through), or a lease given back at a good stop.
   The store adds 1 to `attempt` at every claim and never lowers it (`release` keeps it). So `attempt > 1` covers all
   of these; `failures` and `lost_claims` count only parts of it.
2. **The message ends without a commit and is not claimed again**: a refusal after the closure ran (a result that
   cannot be saved, an abandoned closure), a turn that returned after its maximum duration, the claim limit, an
   admin cancel of the running turn, a commit refused for good. The run stays in its phase (ADR 0080). Then a public
   `Continue`, a `Start`, an operator retry (a new message id, `causedBy` the old one) or a dead-letter redrive is not
   the armed message, so its turn re-arms: a fresh `Continue` with `attempt` 1 replays to the same point. Its own
   counters cannot tell. This is the false negative of a plain count.

No other turn reruns a point. A `Reply` runs no flow code; it only closes a wait, and no closure runs past an open
wait. A `Cancel`, or the main code's last failure, moves to the cleanup, whose journal and keys are new.

## Decisions

1. **`pub fn may_have_run(&self) -> bool` on `Step`**: `attempt > 1` of the armed `Continue` running this execution,
   or the run's mark (2). It is the same for the whole execution and speaks of its one new step; replayed steps do
   not call their closures. Not taken: `attempt()`, a count (Factory's ask): it restarts at 1 after a re-arm, a false
   negative, and invites checks like `== 2`; an enum: the runtime never knows more than "maybe".
2. **The mark is `FlowState::rerun: bool`** (wire `rerun`), written only when true, as `replied` is; a state saved
   without it reads false (`#[serde(default)]`). The re-arm turn sets it when it replaces an armed `Continue`
   (`rerun || armed.is_some()`): one that failed, was cancelled, or is still pending, run or not. That turn commits
   anyway, so there is no extra turn. A replaced message that never ran gives a false positive. Not taken: the
   replaced message's id (it adds only a diagnostic the message records already give); a header on the next
   `Continue` (a wire convention no contract hash checks, so an old host in a mixed fleet would drop it silently).
3. **Passed on while nothing is saved, cleared by progress.** A turn that runs flow code, saves nothing and arms again
   (a sleep or a deadline not due, `Latch::Waiting`) sets `rerun` to its `may_have_run()`; this also covers a store
   clock that steps back. A new entry, a closed wait (by a `Continue` or a `Reply`), a park, a `Cancel`, a last failure
   and an end clear it: the next point is new, or nothing is armed. A `Reply` that keeps a partial reply leaves it.
4. **Never set for a new or parked run**: the re-arm has nothing to replace, and nothing can have run past an open
   wait. It keeps the state's value, false unless a host created the run with `rerun: true` and saved progress.
5. **The cleanup sees the same** through `Cleanup`'s `Deref`, with the same rules for the cleanup's `Continue`. The
   turn that starts the cleanup clears the mark.
6. **No typed check across fields.** Any value is safe: a wrong `true` only costs a slower step.
7. **Read it before `step.run` and move it into the closure.** The closure cannot reach the `Step`. Never branch flow
   code on it: as with `replaying()`, a helper called only on one side makes the next replay miss the journal.
8. **Not known, and said so in the rustdoc**: a new life of a run (deleted and created again, as a supervisor restart
   does: an empty journal and the same keys), and a run created with saved progress unless its state sets `rerun`.
9. **Every flow's contract changes.** The field is in the state schema, so every flow type's contract hash changes.
   The hash is checked when a node starts and on each lease request of a worker, not on each claim: a node that
   started on the old contract keeps claiming until it stops. So the promise holds once every old node and worker of
   the flow type has stopped before the new contract is registered: the maintenance-window procedure of "Changing a
   contract" in `docs/operations.md` (or a new type name, which old code never runs). `flow-journal-time`, later in
   0.32.0, breaks the same contracts.
   Rust code that builds a `FlowState` by all its fields adds `rerun: false`. ADR 0092: it changes a state contract and
   adds a promise flow code relies on; no guarantee changes, the step still runs at least once (G4).

## To decide: picks

- **What it returns**: a yes/no, not the claim number (1).
- **Which cases count**: a lost claim and a retried failure, through `attempt`; an operator retry or a redrive of a
  failed `Continue`, through the re-arm's mark; a parked wait resumed by its reply sets nothing, as nothing ran past it.
- **The cleanup**: yes, the same (5).

For Factory: there is no count, so no "from 0 or 1". It is true on every new claim of the same `Continue`, so on each
retry of the step whatever the cause, not only after a node restart, and after a re-arm that replaced an armed
`Continue`. It is false on the first claim of a `Continue` armed by progress.

## Tests

Virtual-time tests with `TestActors`, a flow whose closures record `may_have_run()`:

- A run of several steps without failures: every closure sees false, and no state has `rerun`.
- A closure that fails once with a retryable error sees true on its retry; the next step sees false.
- `claim_and_abandon` on the armed `Continue`: the claim that replaces it sees true.
- A closure whose first result holds a NUL (the turn fails for good), then a public `Continue`: the state has `rerun`
  and the rerun sees true; the same with `ActorSystem::retry_message` on the failed `Continue`.
- A public `Continue` during a sleep: `rerun` stays through the early turn, the step after the sleep sees true, its
  commit clears `rerun`, and the next step sees false.
- A public `Continue` to a parked run, then the reply: the next step sees false.
- A cleanup closure that fails once sees true on its retry; the cleanup's first step sees false after a `Cancel`.
- A new life: a run whose first closure fails once (its retry sees true) is deleted and created again under the same
  address; the new life's first step sees false.
- A state without `rerun` reads false; `rerun` is written only when true; a run created with `rerun: true` and saved
  progress sees true at its first new step.

## Contract files

`docs/reference/contracts` holds no flow contract and does not change. What changes:
`crates/cicada-actors/tests/contracts/test.sign-up.json` and the constant `FLOW_HASH_OF_0_27_0` in
`crates/cicada-actors/tests/wire_formats.rs` (asserted before the snapshot check, so the update variable does not
rewrite it: it becomes `FLOW_HASH_OF_0_32_0` with the new hash, as part of the intended change);
`sample-service/tests/contracts/flows.onboarding.json`, `sample-service/tests/contracts/e2e.flow.json` and their
hashes in `sample-service/tests/contract-texts.json`. The state samples of `sample-service/tests/states` keep their
JSON, as `rerun` is false there.

## Docs

No doctest, link, guarantee row or skill route breaks: no doc block builds a `FlowState` by all its fields, and
`FlowState::new`'s JSON stays the same. The builder writes the rustdoc of `may_have_run` and of the field, and names
the method in `Step::run`'s for find-or-create effects. The handoff asks for:

- the actors guide's flows section: a find-or-create recipe. Read `step.may_have_run()` before the step and move it
  into the closure; look for the thing by a marker (the step key). When it is true and nothing is found, the earlier
  attempt's create may still be in flight: wait the outside call's request timeout plus the other system's list delay,
  then look again before creating. Never branch the flow on it; what it does not know (8). A row in the flows table;
- the flows line of `docs/architecture.md`: a step can ask whether its delivery may have run it before;
- the upgrade guide for 0.32.0: every flow's contract hash changes (with `flow-journal-time`). The hash is checked at
  a node's start and a worker's lease request, not per claim, so stop every old node and worker of a flow type before
  the new contract is registered (a maintenance window), or move new runs to a new type name; only then does
  `may_have_run()` keep its promise. `rerun: false` in `FlowState` literals.

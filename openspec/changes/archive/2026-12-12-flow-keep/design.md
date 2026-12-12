# Design

A flow may say how long an ended run stays. When that time has passed, the run deletes itself, with its children and
their mailboxes. The default is as today: an ended run stays until it is deleted. It changes the contract of every flow
(a new message and a state field), so it raises Cicada's base version of flows (`FLOW_VERSION`, 0 to 1, from
`type-version-snapshots`) and needs an ADR:
[ADR 0101](../../../docs/adr/0101-a-flow-run-removes-itself-after-a-time.md). It lands after 0.34.0 is released, so
every node checks hashes in its claims before the flows' version goes up. **BREAKING** (`FlowState` and `FlowMsg` gain
members), 0.35.0.

## Decisions

1. **`Flow::keep(&self) -> Option<Duration>`, default `None`.** It takes `&self`, so a host reads it from its settings.
   One time for every end (done, cancelled, failed). `None`, or a keep that would end after `MAX_INSTANT`, keeps a run
   until it is deleted, as today. Not taken: a longer time for a failed run (a second setting nobody asked for).

2. **The time starts once the caller has its outcome.** A run with a saved route arms the removal in the turn that
   sends the outcome (its turn of its own, ADR 0081); a run without a route in the turn that ends it. The arm is a
   `FlowMsg::Remove` to itself sent `.at(now + keep)`, with `now` the turn's time, and `removes_at` holds that instant.
   The saved instant decides: a later change of `keep` affects only runs that arm afterwards. A run that runs or
   cleans up arms nothing.

3. **A run a flow requested never removes itself (review B1).** A run whose saved route is a flow's ([`Step::request_flow`])
   arms nothing: a child goes with its caller, an independent one stays until deleted. `Cleanup::cancel_flow` sends
   `Cancel` to a child whose outcome no closed wait kept; a removed child would reject every cleanup commit of its
   parent (S2), leaving it cancelling for good. Not taken: `Turn::parent` (the claim and the lease bodies would carry
   the parent: a core and wire change); a `child` mark in the state (one more field, missed by a child created by
   hand).

4. **`FlowMsg::Remove`** acts only when `removes_at` is set and the turn's time is at or after it: it stops the run
   (`Turn::stop`) with its descendants and their mailboxes in one commit, and their watchers get `Stopped`. Otherwise
   it changes nothing: on a running run, before its time, or on a run that never armed one (whose outcome may still be
   unsent). A lost `Remove` (purged by an operator, or failed for good) leaves the run until it is deleted; nothing
   arms it again.

5. **Runs that ended before have no removal (review note 5).** Nothing arms them, and `Continue` is unchanged. A host
   deletes its old ended runs once, as it can today; the actors guide shows how. Not taken: a `Continue` that arms it
   (new behaviour on a message hosts send for other reasons, while the host's sweep is one call per run either way).

6. **What goes with a run.** Removing a run removes its children as a delete does now: at once, without their
   cleanup. A run cancels or waits for what it started before it ends. A container actor removed before its
   `output_retention` leaves its outputs, so a host keeps runs at least that long; a container left behind is reported
   by the orphan watch.

7. **The key comes back.** Once a run is gone, a create with its key starts a new run, whose step keys repeat the old
   ones. The rustdoc of `FlowRun::key` ("never reused ... also after a delete") and of `FlowRun::start`, `start_in`
   and `start_child_in` ("safe to repeat") say: while the run exists. A caller that may ask twice after the keep
   remembers what it asked, or never repeats a key.

8. **Contract and version.** `FlowMsg` gains `Remove` (`{"type":"Remove"}`); `FlowState` and its wire `RawState` gain
   `removes_at` (`removesAt`, an instant, left out when null), and the typed check refuses it on a run that has not
   ended. `cicada_actors::flow::FLOW_VERSION` goes from 0 to 1, so every flow's contract replaces its registration in a
   rolling upgrade from 0.34 and hosts raise nothing. The raise promises that 0.35 reads every flow state saved since
   0.17 (states only gained defaulted fields; review Q2): `a_new_type_name_runs_next_to_a_registration_of_0_17...` in
   `examples/tests/flow_onboarding.rs` becomes a test that a 0.35 binary takes over that registration and finishes the
   old run after a host `Continue`. A message of 0.17 left in a mailbox is outside it: its turn fails, and a host
   `Continue` recovers the run. Should a saved state of an earlier release not decode, the builder stops and reports.

## Breakage

- Code: `FlowState` and `FlowMsg` literals and exhaustive matches add `removes_at` and `Remove`: **BREAKING**, 0.35.0.
  `Flow::keep` has a default.
- Contracts: every flow's. The snapshots rewritten with `CICADA_UPDATE_CONTRACTS=true`:
  `crates/cicada-actors/tests/contracts/test.sign-up.json`, and the sample service's `e2e.flow.json` and
  `flows.onboarding.json`. `docs/reference/contracts` holds no flow.
- Specs: `flows` requirements on ended runs, the typed start and the two upgrade scenarios are modified.
- Doc blocks: a guide block that matches `FlowMsg` exhaustively or builds `FlowState` by fields breaks; the builder
  checks with `cargo test -p cicada-examples --doc` and names any as blocking.
- Handoff: the actors guide (keep, which runs remove themselves, the sweep of old runs, the key after removal,
  children and outputs), the containers guide ("Never reuse a key" and `output_retention` against a run's keep), the
  upgrade guide (0.35.0: every node on 0.34 first; flows replace their registrations; record flow snapshots again),
  `docs/architecture.md` (a run removes itself).

## Design review

Round 1 (`flow-keep.design.1`, not yet): B1 taken as decision 3, with the rule for children in decision 6; B2 the four
`flows` requirements are modified, with an upgrade scenario, and the 0.17 test changes (decision 8); B3 decisions 1, 2
and 4 (the last instant, the saved time, `Remove` only when due, a lost one). Notes 1 to 5 taken (`.at`, outputs and
key in the handoff, rustdoc, the snapshot paths, hosts delete old runs). Q1 and Q2 were decided in the loop: no child a
flow requested removes itself; yes, 0.35 reads states back to 0.17.

# Docs handoff for flow-keep

Version: 0.35.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A flow run can remove itself a set time after its end (ADR 0101). **BREAKING**, 0.35.0.

- `Flow::keep(&self) -> Option<Duration>`, `None` by default: an ended run stays until it is deleted, as before. It
  takes `&self`, so a host reads it from its settings. One time for every end: done, cancelled or failed.
- The time starts once the caller has its outcome. The turn that sends the outcome to an actor route (a run started
  with `FlowMsg::start(ReplyRoute::actor(..))` or `FlowRun::start_child_in`), or the turn that ends a run without a
  route (a host start with `FlowRun::start`, `start_in` or a plain `Continue`), sends the run `FlowMsg::Remove` due at
  that turn's time plus the keep, and saves that instant as `FlowState::removes_at` (`removesAt` on the wire, written
  only when set).
- A run a flow requested (`Step::request_flow`, a flow's reply route) never removes itself: its caller's cleanup may
  still send it `Cancel` (`Cleanup::cancel_flow`), and a send to a removed run would reject the caller's commit. A
  child goes with its caller.
- A keep that would end after `MAX_INSTANT` arms nothing. A `Continue` never arms a removal, so runs that ended before
  0.35.0 have no removal: the host deletes them once, skipping every run whose saved `reply` route belongs to a flow
  (`reply.run` is set), as section 1 says.
- `FlowMsg::Remove` (`{"type":"Remove"}`) acts only when `removes_at` is set and the turn's time is at or after it: it
  stops the run (`Turn::stop`), deleting it with its descendants and their mailboxes in one commit, without their
  cleanup; the watchers of the run get `Stopped` (cause `stopped`). Otherwise it writes nothing: on a running or
  cancelling run, before its time, or on a run that never armed one, whose outcome is then still sent.
- The saved instant decides: a later change of the keep affects only runs that end afterwards. A lost `Remove` (purged
  by an operator, or failed for good) leaves the run with its `removes_at` until it is deleted; nothing arms it again.
- Once a run is gone, `FlowRun::start` with its key creates a new run that starts from its first step, and its step
  keys repeat the old ones. The rustdoc of `FlowRun::key`, `start`, `start_in` and `start_child_in` now says "safe to
  repeat while the run exists".
- The contract of every flow changes: `cicada_actors::flow::FLOW_VERSION` goes from 0 to 1 (ADR 0100), so every flow
  type's contract replaces its registration of 0.34 or earlier at a node's start, with no change in the host's code.
  0.35 reads every flow state saved since 0.17. Every node must run 0.34 before any runs 0.35: a 0.33 node does not
  check the registered hash in its claims. A message of 0.17 left in a mailbox fails its turn; a host `Continue`
  recovers the run.
- `cicada-test`: `version_problem`'s same-version sentence no longer ends with "(delete the snapshot to record a new
  type)"; `check_contracts` still adds it for a snapshot. `describe_changes` lists `version 1 -> 2` and
  `base version 0 -> 1`. Flow snapshots recorded before show base version 0: record them again with
  `CICADA_UPDATE_CONTRACTS=true`, and they show `"baseVersion": 1`.

Proved by `crates/cicada-actors/tests/flow_keep.rs` (every scenario of the spec's "An ended run removes itself after
its keep", "Remove acts only when it is due" and "Started again after the removal"),
`removes_at_belongs_to_ended_runs_and_round_trips` in `crates/cicada-actors/src/flow.rs`,
`a_flow_has_its_version_and_cicadas_base_version` and `the_contract_of_a_test_flow_matches_its_fixture` in
`crates/cicada-actors/tests/wire_formats.rs`, and `an_upgraded_binary_takes_over_a_registration_of_0_17_and_finishes_its_run`
and `an_upgraded_binary_replaces_a_registration_at_base_version_0` in `examples/tests/flow_onboarding.rs`, which
replace `a_new_type_name_runs_next_to_a_registration_of_0_17_that_an_upgraded_binary_cannot_host`.

## 1. Removing ended runs

**Where.** `docs/guide/actors.md`, `Flows`: a new sub-heading after `How a run ends`, such as `Removing ended runs`;
and one clause in `How a run ends` where it says an ended run keeps its state until it is deleted.
**Text.** An ended run stays in the store until it is deleted, unless its flow sets a keep: `fn keep(&self) ->
Option<Duration>`, read from the host's settings, the same for every end. The time starts once the caller has the
outcome (for a run without a caller, when it ends); the run then saves `removes_at`, the instant it removes itself, and
goes at that time with its children and their mailboxes; its watchers get `Stopped`.

```rust
impl Flow for Report {
    const TYPE: &'static str = "report";
    type Input = String;
    type Output = ();

    fn keep(&self) -> Option<Duration> {
        Some(self.keep) // from the host's settings, such as 30 days
    }
    // ...
}
```

(Compiled as the doc example of `Flow::keep` in `crates/cicada-actors/src/flow.rs`; the tests are in
`crates/cicada-actors/tests/flow_keep.rs`.)

Which runs remove themselves when their flow has a keep: a run started by a host (`FlowRun::start`, or a create and a
plain `Continue`); an independent run that an actor's turn started with `FlowRun::start_in`, which has no caller; a run
with an actor caller (`FlowMsg::start` with an actor route, and `FlowRun::start_child_in` included); and a child a flow
started with a plain `send(Target::child(..), ..)`, which has no reply route. After the removal, a send without a
create to such a run fails: in a turn it fails the sender's commit, and a host's `send` gets `NoSuchInstance`. A send
with a create (`FlowRun::start`, `start_in`, a flow's `Target::child` or `Target::create`) makes a new run under the
key instead. A run that a flow requested (`request_flow`, a flow's
reply route) never removes itself: it goes with its caller, or, created independent, stays until deleted. A changed
keep affects only runs that end afterwards; `removes_at` keeps the time saved at the end. Runs that ended before
0.35.0, and a run whose `Remove` was purged, stay: delete them once, for example by listing the type's runs with
`ActorSystem::list_actors_with_state` (prefix: the flow's type name), keeping those whose `status` is `done`,
`cancelled` or `failed`, skipping every run whose saved `reply` route belongs to a flow (`reply.run` is set), and
calling `delete_actor` (or `cicada delete actor`) for each. Never delete such a run: its caller's cleanup may still
send it `Cancel` through `cancel_flow`, and a send to a deleted child fails the caller's commit, so the caller stays
cancelling for good.
**Caveats.** The children of a removed run go at once, without their cleanup: a run cancels or waits for what it
started before it ends. A removed run's key starts a new run whose step keys repeat the old ones: a caller that may ask
twice with one key after the keep remembers what it asked, or never repeats a key. `Remove` sent by hand does nothing
before the saved time.

## 2. Containers removed with a run

**Where.** `docs/guide/containers.md`, the list item that starts `**Never reuse a key**`, and the paragraph on
`ContainerSettings::output_retention`.
**Text.** A container actor that a flow run created as its child is removed with the run once the run's keep passed.
Give the flow a keep at least as long as `output_retention`: a container actor removed earlier leaves its stored log
and files behind, and the orphan watch (`OrphanWatch`) reports a container left behind. "Never reuse a key" holds for
a run's key too: a removed run's key starts a new run, whose child keys repeat the old ones.
**Caveats.** Nothing removes the outputs of a container actor that went with its run before its output retention.

## 3. Upgrade to 0.35.0

**Where.** `docs/how-to/upgrading.md`, a new `Upgrade to 0.35.0` section above `Upgrade to 0.33.3` (after a 0.34.0
section, if the docs session writes one).
**Text.** Every node and worker runs 0.34 before any runs 0.35: a 0.33 node does not check the registered hash in
its claims (ADR 0100). Flows raise Cicada's base version (`FLOW_VERSION` 1, ADR 0101), so every flow type's contract
replaces its registration at the first 0.35 node's start, in a rolling upgrade; the host raises no `VERSION`. 0.35
reads every flow state saved since 0.17; a 0.17 message still in a mailbox fails its turn, and a host `Continue`
recovers the run. Record the contract snapshots of flows again with `CICADA_UPDATE_CONTRACTS=true`: they gain
`"baseVersion": 1`, and the message `Remove` and the field `removesAt`. Rust code that builds `FlowState` by all its
fields adds `removes_at: None` (or `..`), and an exhaustive `match` on `FlowMsg` adds `FlowMsg::Remove`. Give a flow a
keep only once every node runs 0.35; runs that ended before do not remove themselves: delete them once with the steps
of section 1, which skip every run whose saved `reply` route belongs to a flow (`reply.run` is set).
**Caveats.** The upgrade of 0.17 registrations by a new type name (the `flows.onboarding-v2` advice under
`Upgrade to 0.18.0` and `Upgrade to 0.32.0`) is no longer needed from 0.35: the base version takes the old
registration over.

## 4. Every flow's hash changes once in 0.35

**Where.** `docs/guide/actors.md`, `Flows`, the paragraph that starts "From 0.34.0 a flow has `const VERSION: u32`"
(near line 1302).
**Text.** Replace "A flow written before keeps its hash." with: "0.34.0 kept every flow's hash (`FLOW_VERSION` 0); 0.35.0
raised `FLOW_VERSION` to 1 (ADR 0101), so every flow's hash changes once and its contract replaces the registration in
a rolling upgrade, without a change of the host's `VERSION`."
**Caveats.** Record flow snapshots again after the upgrade: they show `"baseVersion": 1`.

## 5. Architecture

**Where.** `docs/architecture.md`, the `cicada-actors` row, in the durable-flows part after "(ADR 0081)".
**Text.** "; a flow's `keep` makes an ended run remove itself: once its caller has the outcome (or the run ends without
one) it sends itself a `Remove` due after the keep and saves `removesAt`, and the `Remove` stops the run with its
children when due; a run a flow requested arms nothing (ADR 0101)". The clause "done, cancelled and failed runs ignore
`Continue`, `Reply` and `Cancel`" keeps its meaning; `Remove` is the second exception after the outcome.

## Blocking

None. `cargo test -p cicada-examples --doc`, `--test docs` and `--test skill` pass without prose changes.

## Status

Passed: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`, and with `--all-features`
for `cicada-actors`, `cicada-test`, `cicada-examples` and `cicada-sample-service`; `cargo test --workspace` with
`CICADA_PG_URL` (4536 passed, 0 failed); `cargo test --all-features` of those crates; `cargo test -p cicada-examples
--doc`, `--test docs` and `--test skill`; `openspec validate flow-keep --strict`. Not run: the E2E class
`SampleExecutorTest`, left to the batch gate. All prose above is proposed text; the docs session writes it. The
ADR 0101 status line still reads "Proposed for `flow-keep`" and is left for the change loop.

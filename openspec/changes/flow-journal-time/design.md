# Design

A run's journal says what each step returned, not when; Factory saves 7 clock steps per run to show progress. The
owner approved J4 on 2026-12-08: each entry keeps the time of its turn, and `FlowState` gets three readers.
[ADR 0093](../../../docs/adr/0093-a-flow-journal-entry-keeps-its-time.md) records it. It lands after
`flow-step-attempt` (ADR 0092), which breaks the same contracts in 0.32.0.

## Decisions

1. **The claim's store time, `turn.now()`** (fixed for the turn; `Step::now` is the same value). Every turn has it;
   it is the clock of sleeps and deadlines, so a new sleep's `until - at` is its duration and a timed-out wait's `at`
   is at or after its `until`; it is exact on virtual time. A step's time is when its turn was claimed, before its
   closure ran; turns that save sends, waits and closes are short. Not taken: the commit time (not known in the turn:
   the core encodes the state, then the store commits; the store would have to write into the state);
   `turn.current_time()`, the claim plus the node's elapsed time (nearer the end of a long closure, but two clocks).
2. **A field on each variant, `at: Option<Timestamp>`** (wire `at`), with `pub fn at(&self) -> Option<Timestamp>` on
   `JournalEntry` next to `id()`, for cleanup entries and the open wait. Not taken: a wrapper struct (breaks every
   pattern and literal of `JournalEntry`, and nests or flattens the tagged wire form).
3. **Old entries: `#[serde(default)]`, written only when set.** An entry saved before reads `None`; a journal saved
   before writes back unchanged; every new entry has a time. Not taken: a default such as the epoch (a wrong time that
   looks real); `null` as for `until` (rewrites old entries for nothing).
4. **A closed wait has the time of the turn that closed it.** A wait saved open gets its turn's time; the turn that
   closes it (a `Reply`, or a `Continue` that times it out or finds enough replies) sets `at` again with `outcome` and
   `received`. An open wait's time says since when the run waits; a closed one's when the answer came, which is what
   Factory's permit, place, fetch and end times are. A wait saved closed (early reply) has its one turn's time; an old
   open wait gets one at its close. Not taken: keep the open time (Factory keeps its clock steps); two times on a wait
   (wider than approved). The reply turn still decides without the clock and only records the time (amends ADR
   0044's "never reads the clock"; the `FlowActor` rustdoc follows).
5. **The cleanup's entries get the same field**, by the same rules: same type. The interrupted main wait of a
   cancelling run is never closed, so it keeps its open time.
6. **Several entries in one turn** do not happen (ADR 0031): a turn pushes one new entry (`Latch::New` in `settle`)
   or closes one wait (`close`, from `settle` or `accept`); those two places set `at`. Should a later change write
   more, they share the turn's time.
7. **No check, no replay.** Replay compares kind and id (and a wait's requests, mode and deadline), never `at`; the
   state checks ignore it. A journal given at the create keeps its times, or none, as trusted progress. A store clock
   that steps back can give a later entry an earlier time: journal order stays the order.
8. **Readers by main entry id, as `result`** (main and cleanup ids are separate namespaces):
   - `at(&self, id: &str) -> Option<Timestamp>`: the main entry `id`'s time, any kind; `None` for no such entry or
     one saved before this release (`journal` tells them apart).
   - `selected_reply<T: DeserializeOwned>(&self, id: &str) -> Option<Result<T, serde_json::Error>>`, `id` a main
     request's entry id: its kept reply once a closed wait of either journal selected it (in its `received`), decoded;
     `Some(Err)` when it does not decode. A cleanup wait counts: ADR 0091's cleanup waits on the main `permit` for
     `cancelled`. `None` for an id that is no main request, and while no closed wait selected it (no wait yet, an open
     wait, a reply kept early, a first wait's loser, one missing from a timed-out all wait). As replay: the selection,
     not replies kept later. Named so it does not clash with the field `reply`, the caller's route (ADR 0081). Not
     taken: a `Request<T>` or `MessageId` argument (a reader of the state has the ids, not the handle).
   - `open_wait(&self) -> Option<&JournalEntry>`: the last main entry while running, or the last cleanup entry while
     cancelling, when it is a wait without an outcome, parked or with a deadline; `None` otherwise, also for the
     interrupted main wait of a cancelling or ended run. Its `id()` and `at()` say which and since when. Not taken:
     the id only (loses time, deadline and requests); an `OpenWait` type (fields the entry has).
9. **Every flow's contract changes**: `at` is in the state schema. ADR 0093; no guarantee changes.

To decide, picks: the claim's store time (1); an entry saved before reads `None`, absent on the wire (3); readers (8).

## Upgrade

Registered contracts do not match. As for 0.18.0: a 0.32 host refuses a flow registration of an earlier release with
`ContractConflict`, and so does a 0.32 worker over HTTP, which registers its contracts when it starts
(`Worker::initialize`, `PUT /types/{name}`); once 0.32 registered the type, an older host or worker fails to start the
same way. An old worker still running after its type's registration was deleted or replaced gets `ContractMismatch`
at its next lease request and stops. The store need not be deleted: no migration, and other types keep their
registrations. Per flow type: a new type name while old binaries finish the old runs (0.32 still reads their states,
without times), or a maintenance window: stop its hosts and workers, delete its runs (children go with them), then its
registration (`cicada delete type`, refused while runs exist), and start 0.32 hosts. Runs exported first can be created
again from their saved state (0.18.0's restore procedure); create running and cancelling ones with `"rerun": true`: a
run created again is a new life, which ADR 0092's `may_have_run()` cannot see otherwise. With ADR 0092 it is one move.
Rust literals of a variant add `at: None`; patterns that name every field add `..`.

## Tests and contract files

Virtual-time tests with `TestActors`, one per scenario of both spec deltas. Test code with variant literals or full
patterns is updated: `examples/tests/samples.rs` (lines about 195-210), `examples/tests/flow_onboarding.rs:87` (a
literal with no time), `crates/cicada-actors/tests` and `sample-service/tests/state_samples.rs`. `FLOW_HASH_OF_0_32_0`
in `crates/cicada-actors/tests/wire_formats.rs` (from `flow-step-attempt`) is asserted before the snapshot check, so
the update variable does not rewrite it: the builder replaces its value and doc comment (`at`, ADR 0093).
`CICADA_UPDATE_CONTRACTS=true` rewrites `crates/cicada-actors/tests/contracts/test.sign-up.json`, the sample service's
`e2e.flow.json`, `flows.onboarding.json` and `contract-texts.json`. Old state samples keep their JSON; one with times
is added; `e2e.flow` changes, so `SampleExecutorTest` runs. `docs/reference/contracts`, `docs/openapi.json` and
`docs/reference/cli.md` stay: no ready-made actor holds a journal.

## Docs

No doctest, link, guarantee row or skill route breaks: no doc block builds or fully matches a `JournalEntry`, and
`FlowState::new`'s JSON stays. The builder writes the rustdoc. The handoff asks for:

- the actors guide, next to `state.outcome`: `at`, `selected_reply` and `open_wait` from 0.32.0, a progress example in
  place of clock steps; a closed wait's time is its answer's, a step's its turn's start; old entries have none; flow
  code still reads clocks only inside steps;
- the flows part of the `cicada-actors` row of `docs/architecture.md`: each entry keeps the store time of the turn
  that saved it, or that closed it for a wait;
- the upgrade guide for 0.32.0 (the Upgrade section and the new hashes, with ADR 0092's note), and its line in the
  Upgrading list of `docs/operations.md`.

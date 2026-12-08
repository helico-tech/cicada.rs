# Docs handoff for flow-journal-time

Version: 0.32.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`cicada-actors`: each `JournalEntry` variant gets `at: Option<Timestamp>` (wire `at`, written only when set), and
`JournalEntry::at()` reads it (ADR 0093). It is the store time at the claim of the turn that saved the entry: the same
`turn.now()` that sleeps and deadlines count from, fixed for the turn, so a new sleep's `until - at` is its duration. A
step's time is when its turn was claimed, before its closure ran. The turn that closes a wait sets the wait's `at`
again: a `Reply` that brings enough replies, or a `Continue` that times it out or finds enough kept replies. So an open
wait's time says since when the run waits, and a closed wait's when its answer came. A wait saved closed (its reply was
kept early) has its one turn's time. The cleanup's entries follow the same rules; the interrupted main wait of a
cancelled run is never closed and keeps its open time. A turn saves at most one entry.

An entry saved before 0.32.0 reads `None` and is written back without `at`; an old open wait gets a time when it
closes. Replay and the state checks never read `at`; a journal given at the create keeps its times, or none. A store
clock that steps back can give a later entry an earlier time: journal order stays the order of a run.

Three readers on `FlowState`:

- `at(id) -> Option<Timestamp>`: the time of the main entry `id`, any kind; `None` for no such entry, or one saved
  before 0.32.0 (`journal` tells them apart).
- `selected_reply::<T>(id) -> Option<Result<T, serde_json::Error>>`: the kept reply to the main request `id`, decoded,
  once a closed wait of either journal selected it (a cleanup wait on a main request counts, as ADR 0091's cleanup that
  waits on the main `permit` for `cancelled`); `Some(Err)` when it does not decode as a `T`; `None` for an id that names
  no main request (a step, a wait, a cleanup id), and while no closed wait selected it: no wait yet, an open wait, a
  reply kept before its wait, the loser of a first wait, a request whose reply a timed-out wait did not get. Like
  replay, it gives the selection, not a reply kept later.
- `open_wait() -> Option<&JournalEntry>`: the last main entry while running, or the last cleanup entry while
  cancelling, when it is a wait without an outcome, parked or with a deadline; `None` otherwise, also for the
  interrupted main wait of a cancelling or ended run. Its `id()` and `at()` say which wait and since when.

A reply turn still decides without the clock; it only records its claim time (amends ADR 0044's "never reads the
clock"; the `FlowActor` rustdoc says so).

Breaking: the field is in the state schema, so every flow type's contract hash changes again, on top of ADR 0092's
`rerun` in the same 0.32.0 (test flow: `sha256:2b4dc7d869f2f5a751468f19f012cb4c142c7f01152def1209b1af94f2d45920`).
Rust code that builds a `JournalEntry` by its fields adds `at: None`; a pattern that names every field adds `..`; a
test that compares an entry the runner wrote with a literal includes its time.

Proved by, in `crates/cicada-actors/tests/flow.rs` under "Journal times (flow-journal-time, ADR 0093)":
`each_new_entry_keeps_the_claim_time_of_its_turn_and_a_timeout_sets_its_own`,
`a_wait_closed_by_a_reply_takes_the_time_of_the_reply_turn`,
`a_reply_after_the_deadline_without_a_timer_records_its_own_time`,
`cleanup_entries_keep_the_times_of_their_turns_and_the_interrupted_main_wait_keeps_its_own`,
`an_old_journal_keeps_no_times_and_its_open_wait_takes_the_time_of_its_close`,
`the_state_gives_an_entrys_time_its_open_wait_and_the_reply_its_wait_selected`,
`a_reply_kept_before_its_wait_is_selected_by_the_wait`, `a_first_wait_selects_one_reply_and_not_its_losers`,
`a_wait_with_a_deadline_is_open_until_it_times_out_without_a_selected_reply` and
`a_cleanup_wait_on_a_main_request_is_the_open_wait_and_selects_its_reply`; in `crates/cicada-actors/src/flow.rs`
`an_entry_without_a_time_reads_none_and_is_written_without_it`, `replay_ignores_the_time_of_an_entry` and the doctests
of `FlowState::at`, `selected_reply` and `open_wait`; `the_contract_of_a_test_flow_matches_its_fixture` (new
`FLOW_HASH_OF_0_32_0`) and `the_states_a_flow_writes_pass_their_samples` in
`crates/cicada-actors/tests/wire_formats.rs`; the sample service's contract snapshots and the state sample
`sample-service/tests/states/flow-onboarding/timed.json`.

Also from the code review of `flow-step-attempt`, a test only:
`each_path_that_saves_closes_parks_fails_or_ends_clears_a_mark_given_at_the_create` (a closing `Reply`, a park, a
deadline that runs out, a final main failure and the end of a run each clear a `rerun` given at the create; a sleep not
yet due on a second claim passes `may_have_run()` on without the mark). No user-visible change from it.

## 1. Progress from the run's state

**Where.** `docs/guide/actors.md`, `Flows`, next to the paragraph on `state.outcome` (how a client reads how a run
ended).
**Text.** For example:

> From 0.32.0 each journal entry keeps the time of the turn that saved it, so a host shows a run's progress from its
> state without steps that only record the clock. `state.at("permit")` is when the request `permit` was saved;
> `state.selected_reply::<PermitNotice>("permit")` is the reply its wait selected, once that wait closed;
> `state.open_wait()` is the wait the run is parked in now, with its `id()` and `at()`. A closed wait's time is when
> its answer came (the turn that closed it); a step's time is when its turn started, before the closure ran. Entries
> saved before 0.32.0 have no time. Flow code still reads clocks only inside steps: `Step` shows no times.

```rust
let state: FlowState<Input> = client.state(&run).await?.expect("the run exists");
let permitted = state.journal.iter().find(|e| e.id() == "permitted").and_then(JournalEntry::at);
let placed = state.at("place");
if let Some(wait) = state.open_wait() {
    println!("waiting in {} since {:?}", wait.id(), wait.at());
}
```

Not compiled anywhere yet: the docs session writes it against the guide's hidden items (a `no_run` block with a client
and a flow input, as the guide's other client blocks do). The doctests of `FlowState::at`, `selected_reply` and
`open_wait` in `crates/cicada-actors/src/flow.rs` show each reader on a literal state.

**Caveats.** The time is the store time at the turn's claim, not the commit: a long step closure ends later than its
`at`. A store clock that steps back can give a later entry an earlier time; journal order stays the order. A run created
with a journal keeps the times it was given, or none. `selected_reply` gives `None` for a reply kept before its wait
and for a first wait's loser; it never gives a reply that no closed wait selected.

## 2. The architecture's flows line

**Where.** `docs/architecture.md`, the `cicada-actors` row of the crate table, in the durable flows part, near the
`may_have_run` clause of ADR 0092.
**Text.** "; each journal entry keeps the store time of the turn that saved it, or, for a wait, that closed it
(`JournalEntry::at`, read with `FlowState::at`, `selected_reply` and `open_wait`; ADR 0093)".

## 3. Upgrade to 0.32.0

**Where.** `docs/how-to/upgrading.md`, the `Upgrade to 0.32.0` section that `flow-step-attempt` asks for (one section
for both changes), and its line in the Upgrading list of `docs/operations.md`.
**Text.** For example, folded into ADR 0092's paragraph:

> **Version 0.32.0 changes the contract of every flow type, once for both changes.** The flow state gains `rerun`
> (ADR 0092) and each journal entry gains `at` (ADR 0093), so each flow type's contract hash changes. Stored runs decode
> as before: a state without `rerun` reads false, an entry without `at` has no time, and both are written back
> unchanged. Registered contracts do not match: a 0.32 host refuses a flow registration of an earlier release with
> `ContractConflict`, and so does a 0.32 worker over HTTP, which registers its contracts when it starts
> (`PUT /types/{name}`); once 0.32 registered the type, an older host or worker fails to start the same way. An old
> worker still running after its type's registration was deleted or replaced gets `ContractMismatch` at its next lease
> request and stops. The store need not be deleted: there is no migration, and other types keep their registrations.
> Per flow type, either use a new type name while old binaries finish the old runs (0.32 still reads their states,
> without times), or take a maintenance window: stop the type's hosts and workers, delete its runs (their children go
> with them), then its registration (`cicada delete type`, refused while runs exist), and start 0.32 hosts. Runs
> exported first can be created again from their saved state (0.18.0's restore procedure); create running and
> cancelling ones with `"rerun": true`, as a run created again is a new life that `may_have_run()` cannot see otherwise.
> Rust code adds `rerun: false` to a `FlowState` literal with all its fields, `at: None` to a `JournalEntry` literal,
> and `..` to a pattern that names every field of an entry.

The new test flow hash, for those who pin it: `sha256:2b4dc7d869f2f5a751468f19f012cb4c142c7f01152def1209b1af94f2d45920`
(it replaces the `sha256:2295ccd2…` that `flow-step-attempt`'s handoff named). Link ADR 0092
(`docs/adr/0092-a-flow-step-knows-it-may-have-run.md`), ADR 0093 (`docs/adr/0093-a-flow-journal-entry-keeps-its-time.md`)
and `Changing a contract` in `docs/operations.md` with their real anchors.

**Caveats.** A host that drops its clock steps after the upgrade must keep them in code until every run that saved them
has ended, or replay of those runs fails (changed flow code cannot replay a run).

## Blocking

None. No doctest, link, guarantee row or skill route breaks: no doc block builds or fully matches a `JournalEntry`, and
`FlowState::new`'s JSON stays the same.

## Status

Ran `cargo fmt --all --check` (clean), `cargo clippy --workspace --all-targets -- -D warnings` and `cargo clippy -p
cicada-actors --all-targets --all-features -- -D warnings` (clean), `cargo test -p cicada-actors --all-features` (907
passed, 0 failed), `cargo test -p cicada-examples --doc` (67 passed), `--test docs` (11 passed), `cargo test
--workspace` with PostgreSQL (4208 passed, 0 failed; it includes the skill tests), `SampleExecutorTest` in Docker (7
passed) and `openspec validate flow-journal-time --strict` (valid). No doctest, link, guarantee row or skill route
breaks. The text above is proposed; no protected prose is written yet.

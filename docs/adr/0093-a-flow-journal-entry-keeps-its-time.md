# 0093. A flow journal entry keeps the time of its turn

Date: 2026-12-08

## Status

Accepted for `flow-journal-time`. Adds to [ADR 0031](0031-durable-flows.md) and [ADR
0044](0044-flow-requests-waits-and-cancellation.md): a reply turn that closes a wait records its time, and still
decides without the clock. No guarantee changes.

## Context

A journal entry says what a step returned, sent or selected, not when. A host that shows a run's progress (Factory's
dashboard: when a run got its permit, its place, its fetch) adds a step whose result is the clock: one turn more for
each time, 7 per Factory run. The turn that saves an entry has a time already: the store time at its claim, which
sleeps and deadlines count from. The commit time is not known inside the turn: the state is encoded before the store
commits it.

## Decision

- Each `JournalEntry` variant has `at: Option<Timestamp>`: the store time at the claim of the turn that saved the
  entry. The turn that closes a wait sets its `at` again, so an open wait's time says since when the run waits, and a
  closed one's when its answer came. The cleanup's entries follow the same rules. A turn writes at most one entry;
  should a later change write more, they share the turn's time.
- `at` is written only when set, and an entry without it reads `None`: a journal saved before reads and writes back
  unchanged, and an old open wait gets a time when it closes. Replay and the state checks never read it; a journal
  given at the create keeps its times, or none, as trusted progress.
- A step's time is when its turn was claimed, before its closure ran. Not the commit time, which only the store knows,
  after the state is encoded; not the claim time plus the node's elapsed time, which mixes two clocks.
- `FlowState::at(id)` gives the time of the main entry `id`. `FlowState::selected_reply::<T>(id)` gives the kept reply
  to the main request `id`, decoded, once a closed wait of either journal selected it (a cleanup wait on a main
  request included, as ADR 0091's cleanup waits on a permit), and `None` until then; its name keeps it apart from the
  field `reply`, the caller's route (ADR 0081). `FlowState::open_wait()` gives the open wait of the phase the run
  executes.

## Consequences

- A host reads a step's time from the run's state, so the clock steps and their turns go. Flow code still reads clocks
  only inside steps: `Step` shows no times.
- The state schema of every flow type changes, and so does its contract hash. Registered contracts do not match. A
  host of this release refuses a flow registration of an earlier release with `ContractConflict`, and so does a worker
  over HTTP, which registers its contracts when it starts (`PUT /types/{name}`); once this release registered the
  type, an older host or worker fails to start the same way. An old worker still running after its type's
  registration was deleted or replaced gets `ContractMismatch` at its next lease request and stops. The store need not
  be deleted: there is no migration, and other types keep their registrations. Each flow type moves on its own
  ("Changing a contract" in `docs/operations.md`): a new type name while old binaries finish the old runs, or a
  maintenance window that stops the type's hosts and workers, deletes its runs (their children go with them) and then
  its registration, and starts the new hosts. A state saved before decodes, so runs exported first can be created
  again; running and cancelling ones are created with `"rerun": true`, as a run created again is a new life that
  [ADR 0092](0092-a-flow-step-knows-it-may-have-run.md)'s `may_have_run()` cannot see otherwise. With ADR 0092, in
  the same 0.32.0, it is one move.
- Rust code that builds a `JournalEntry` by its fields adds `at: None`, and a pattern that names every field adds
  `..`. A test that compares an entry the runner wrote with a literal includes its time.
- A store clock that steps back can give a later entry an earlier time: the times are for people, and journal order
  stays the order of a run.

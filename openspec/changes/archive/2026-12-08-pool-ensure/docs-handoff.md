# Docs handoff for pool-ensure

Version: 0.32.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

Built together with `scheduler-slot` and `member-probe-timeout` (ADR 0083, one builder, one design in this folder);
their prose is in `openspec/changes/scheduler-slot/docs-handoff.md` and
`openspec/changes/member-probe-timeout/docs-handoff.md`.

## What changed

`cicada-actors` gets two calls for start-up code, shaped as `Scheduler::ensure` (no message, contract or wire change):

- `Permits::ensure(&self, api: &dyn ActorApi, state: PermitsState) -> Result<bool, ActorApiError>`: creates the pool
  with `state`, or, when it exists, sends one `Resize` with `state.capacity`. `true` when this call created it.
- `Placement::ensure(&self, api: &dyn ActorApi, state: PlacementState) -> Result<bool, ActorApiError>`: creates the
  pool with `state`, or, when it exists, sends `Configure` with all four settings of `state` (silence, `maxNodes`,
  `maxWaiting`, `maxHolders`); then, in both cases, sends `Rearm`. `true` when this call created it.

Any `ActorApi` works (ADR 0086): `ActorSystem` in start-up code, `HttpActorApi` in a worker. Build the state with
`PermitsState::new` / `PlacementState::new`, which check the bounds, so `ensure` adds no error of its own; a refusal is
the `ActorApiError` of the create or of a send.

Proved by, in `crates/cicada-actors/tests/permits.rs`: `ensure_creates_a_new_pool_with_its_state`,
`ensure_of_an_existing_pool_resizes_it_and_revokes_nothing`, `ensure_undoes_an_operators_pause`,
`ensure_keeps_the_queue_bound_of_the_create` and `two_ensures_at_once_create_one_pool`; in
`crates/cicada-actors/tests/placement.rs`: `ensure_creates_a_new_pool_with_its_state_and_no_check`,
`ensure_of_an_existing_pool_configures_it_and_keeps_its_nodes_and_target`,
`ensure_arms_a_purged_check_again_at_its_old_time` and `ensure_keeps_the_alert_target_of_an_existing_pool`; and the
doctests of `Permits::ensure` (`crates/cicada-actors/src/permits.rs`) and `Placement::ensure`
(`crates/cicada-actors/src/placement.rs`).

## 1. Permit pool, step 1

**Where.** `docs/guide/actors.md`, `Permit pool`, numbered step 1 ("Host `PermitsActor` (no settings) and create the
pool …").

**Text.** Set the pool up at every start with `Permits::named("builders").ensure(api, PermitsState::new(capacity,
max_waiting)?)` (from 0.32.0), as `Scheduler::ensure` does for a scheduler. It creates the pool, or sends an existing
one a `Resize` with the state's capacity, and returns `true` when it created it. The resize follows its rule: a growth
grants to the head of the queue; a shrink revokes nothing, so holders over the new capacity keep their permits and new
grants wait until fewer hold. An existing pool keeps the `maxWaiting` it was created with, and its holders, queue and
grant numbers. Give every node the same settings: with different ones, the last `ensure` the pool handles wins. The
rustdoc of `Permits::ensure` (`crates/cicada-actors/src/permits.rs`) shows the call.

**Caveats.** Every node start resets the capacity, also one an operator set: a rolling deploy undoes an operator's
`Resize { capacity: 0 }` pause. To keep a pause, give the nodes a capacity of 0 in the configuration they start with. Do not
advise delete and create for a new `maxWaiting`: it drops the holders and restarts grant numbers at 1, which breaks the
fencing of ADR 0058. The present sentence "`maxWaiting` changes only by delete and create" stays true but should not
read as advice.

## 2. Placement pool, step 1

**Where.** `docs/guide/actors.md`, `Placement pool`, numbered step 1 ("Host `PlacementActor` (no settings) and create
each pool with …").

**Text.** Set the pool up at every start with `Placement::named("runners").ensure(api, PlacementState::new(silence,
max_nodes, max_waiting, max_holders)?)` (from 0.32.0). It creates the pool, or sends an existing one a `Configure` with
the state's four settings, and then always sends `Rearm`; `true` when it created the pool. The `Configure` follows its
rule (see **Changing the settings**): an unchanged setting changes nothing, a new silence re-arms the check, a lower
limit removes nothing. An existing pool keeps its alert target, nodes, holders and line. A state's `alerts` counts
only when `ensure` creates the pool: to change the target later, send `PlacementMsg::alerts` (step 2). Give every node
the same settings: with different ones, the last `ensure` the pool handles wins. The rustdoc of `Placement::ensure`
(`crates/cicada-actors/src/placement.rs`) shows the call.

**Caveats.** Every node start resets the four settings, also ones an operator set with `Configure`: a rolling deploy
undoes them. Change the settings in the configuration the nodes start with.

## 3. Placement pool, A lost check

**Where.** `docs/guide/actors.md`, `Placement pool`, the paragraph **A lost check.**

**Text.** Add: `Placement::ensure` sends `Rearm` at every start, so a node start repairs a lost check too; on a pool
with no live node, no contest and no `full` mark it does nothing.

## Blocking

None. No doctest, link, guarantee row or skill route changes: the change only adds API.

## Status

Finishing checks of the batch (`openspec/changes/pool-ensure/tasks.md`, task 6): `cargo fmt --all --check` and
`cargo clippy --workspace --all-targets -- -D warnings` clean; `cargo test -p cicada-actors --all-features` 961 passed;
`cargo test -p cicada-examples --doc` 67, `--test docs` 11, `--test skill` 18 passed; `cargo test --workspace` with
PostgreSQL 4,289 passed, 0 failed; `openspec validate --strict` valid. All text above is proposed; no protected prose
was written.

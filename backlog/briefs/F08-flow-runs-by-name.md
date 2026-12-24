# F08 — `FlowRuns` lists flows by name

Source: the TypeScript plan (ADR 0108): a node must list the runs of flows it does not have as Rust types.

## Problem

The projection `cicada.flow-runs` is told its flows by Rust type: `FlowRuns::of::<F: Flow>()` and `.flow::<F>()`
(`crates/cicada-actors/src/flow_runs.rs:59`, `:64`). Both only keep the name `F::TYPE` (`sources`, `:53`), and the
rows are decoded by shape, as `FlowState<Value, Value>`. A flow hosted by a worker in another language has no Rust
type to pass.

## Change

`FlowRuns::named("flows.onboarding")` and `.flow_named(..)`, next to the typed forms. The name is checked the way a
type name is. Nothing else changes: the row and its schema stay as they are.

## Done when

- [ ] A test: a projection built from names lists the runs of a flow that was registered only as a contract, with
      its status and times.
- [ ] A test: a projection built from one typed and one named flow lists both.
- [ ] The row's pinned schema (`crates/cicada-actors/tests/contracts/cicada.flow-runs.json`) is unchanged.
- [ ] `docs/guide/actors.md` names the form in the section on the flow runs projection.

## Check

```sh
cargo test -p cicada-actors --all-features flow_runs
```

## Out of scope

Finding flows without being told their names.

Verdict: ready for tasks

Blocking

None. Round 1's B1–B3 are settled.

Notes

1. The name. Every ready-made type is `cicada.*`. Decision 3 sends hosts that filter on labels to write their own list, which they would likely call `flow-runs`. After the release, a rename breaks the HTTP path and the CLI. I prefer `cicada.flow-runs` (Q1).
2. Nothing checks decision 4's "Cicada raises `VERSION` when the row changes". Pin the row's JSON Schema with `VERSION`, as `tests/wire_formats.rs` pins the ready-made contracts. Name the public row type and its field types, because `system.rows::<FlowRuns>()` returns it.
3. The proposal's snippet hosts only `review` but names `RunFlow`, so `App` refuses to start (`app-projections` B2). Say what `FlowRuns::new()` with no flow does, and what a type named twice does (refuse or dedupe).
4. Spec, "A sleep that has ended": it reads as if an active sleep would show in `waiting`. With `open_wait()`, every sleep gives null: say "a run in a sleep". Add a scenario for the `type` filter or for a run of a type that is not named. Add to the rustdoc: an added type fills in while reads still say `complete: true`.
5. The handoff misses `AGENTS.md`'s map row for `crates/cicada-actors`. The design has no Tests section: the spec scenarios need `TestActors` tests on virtual time in `cicada-actors`, besides `examples/src/flow_runs.rs`.

Questions

- Q1: `flow-runs` or `cicada.flow-runs`? My pick: `cicada.flow-runs`, to match the ready-made names and leave `flow-runs` free for hosts.

Not checked

- Nothing was built or run. `openspec validate` passed.
- The runner of `app-projections` exists only as a design.
- I read `projection-api`, `-changes` and `-remove` only in part.
- The cost of one state read plus one row write per flow commit, on each node that declares the projection.

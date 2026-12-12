Verdict: not yet

## Blocking

B1. The status body has two readings (design.md decision 2; spec "The list"). The app-projections state "stopped with the complete version" has no field in `{name, version, filters, sources, state, behind, failing, lastScanAt}`. So the builder drops it or invents a shape, which `openapi.json` then pins. Fix: add `servedVersion` (the complete version reads serve, or `null`) and keep `state` a plain string. That also shows "building beside a complete v1".

B2. Paths without a scenario or a decision (decision 3; spec):
- the client gives `None` for `no-such-projection`, but an error from a server without the routes (an upgrade);
- `get rows --all` meets the `409` part way through;
- `filter=repo` without `=` is not decided. I suggest `400`, as `label`.

Fix: decide that and add three scenarios.

## Notes

1. Decision 4 is already done: a54c5cef wrote the HTTP part into ADR 0102. Make it a check.
2. The `409` has a second cause: during a first build, two nodes with different `VERSION` each serve their own. So a load-balanced `--all` gets `409` again and again. Say so in the handoff.
3. `get rows` (table and `-o json`) drops `version` and `complete`, so an operator cannot see a partial first build. Print a line when `complete: false`.
4. The name bound of projection-store (`check_name`, in build) allows `.`, `..` and a leading `-`. reqwest normalises `/projections/..` away, and clap reads `-x` as a flag. Use the type-name rule `[a-z][a-z0-9._-]*` in the start check of app-projections.
5. Not named: the route table in the rustdoc of `cicada-axum/src/lib.rs`, and the doc comments of the two problem types.

## Questions for the owner

None.

## Not checked

The app-projections round 3 result. The TUI source. No build or tests run.

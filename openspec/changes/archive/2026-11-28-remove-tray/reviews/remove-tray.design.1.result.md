Verdict: not yet

## Blocking

1. **Wrong candidates** (design.md, Decision 2). `Stopping` came in 0.22.0 for `App::task` (ADR 0064) and is part of `App::task`'s signature. `App::node_config_for` came from Factory issue 0022 (`app-node-id-after-types`). Neither was made for the tray, so removing them would break Factory and ADR 0064. Fix: drop both from the list. Settle every item's verdict in the design, not in the builder's report. A public removal needs spec deltas before the tasks are written.
2. **Core item missed** (Decision 2, Impact). `worker-stop-now` added `Worker::end_grace` to `cicada` for the tray's Stop Now. It is unreleased, and no code outside the tray's chain uses it. The rule covers only `cicada-app`. Fix: decide `end_grace` too (by the design's own rule it goes), add `cicada` to `Crates:`, and widen ADR 0082's "every cicada-app item".
3. **Spec deltas missing** (specs/). `remote-workers` has "A worker over HTTP hands its host Stop Now" (`StopNow`, `WorkerReady`) and "A stop's grace period can end early" (`end_grace`). Neither is removed.

## Notes

1. Docs list (design.md "Docs this breaks") misses these:
   - `docs/README.md:24`, the menu bar route. Its anchor will break the link check.
   - `docs/architecture.md:377-380`, on `end_grace` and `StopNow`.
   - `docs/guide/core.md:327`, on `end_grace`.
   - `docs/guide/app.md` "When the worker is ready" (a doctest block using `on_worker_ready` and `StopNow`), and lines 402-406 on `tray.toml`.
   - `AGENTS.md:66`, the `openspec/` row's mockup sentence.
2. `on_worker_ready`, `WorkerReady` and `type_names` were published in 0.25.0. Removing them is BREAKING for `cicada-app` hosts too. Mark that in the proposal, and give `upgrading.md` a step for it.
3. `openspec/changes/worker-view/proposal.md:9,30` still plans "a Workers view in the tray".
4. In the change-loop delta, MODIFIED under the same name is simpler than REMOVED plus ADDED under a new name.
5. Say `App::type_names` by name, and its verdict: it stays, because `cicada-app` uses it for Debug and settings. "The listing that the tray spec names" is vague.

## Questions for the owner

None.

## Not checked

That `Cargo.lock` drops nothing shared. Archiving with `retire_capabilities` (validate --strict passes). Each inline symbol in `crates/cicada-tray`.

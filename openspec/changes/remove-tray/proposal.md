# Proposal

## Why

The owner ruled the tray a design mistake on 2026-11-28: "No Tray, No Inspector". `remove-inspector` removed the
inspector; the tray (`cicada-tray`, ADR 0074, published in 0.25.0) and everything made for it go too, before 0.26.0.
With no GUI left, the change loop's GUI rules go as well.

## What Changes

- **BREAKING**: `crates/cicada-tray` is deleted from the workspace, with `examples/menu-bar-worker.rs`; 0.26.0 and later
  publish no `cicada-tray`. Projects that use it stay on 0.25.0 or drop it.
- **BREAKING**: `cicada-app` and `cicada` lose what exists only for the tray (the design lists each item):
  `App::on_worker_ready`, `WorkerReady` and `App::type_names` (published in 0.25.0), `StopNow`, `Worker::end_grace`,
  and the config-file layer the Settings window added (with the reserved config name `tray.toml`); `cicada config`
  works as in 0.25.0.
- The specs `tray` and `menu-bar-tray` are removed; ADR 0082 supersedes ADR 0074.
- The change loop's GUI rules (mockup boards, departures, the manual GUI check) are removed from the change-loop skill,
  `openspec/config.yaml` and the `change-loop` spec. 0.26.0 has no manual GUI check.
- The unreleased 0.26.0 CHANGELOG entries for the tray go; a Removed line names the crate.

## Out of scope

- The terminal UI of `cicada-app` stays.
- The two-model review rule (the owner stopped GPT builders and reviewers the same day): a separate process change.
- Archived changes and released tags stay as they are.

## Order

After `reply-route`. Before `flow-ends`.

## Impact

Crates: cicada-tray, cicada-app, cicada, cicada-examples.

Deletes a published crate; ADR 0082; docs owned by the docs session (README, AGENTS.md, docs/architecture.md,
docs/README.md, docs/guide/app.md with its tray and worker-ready doctests, docs/guide/core.md, docs/how-to/install.md, docs/how-to/upgrading.md, skills/cicada/SKILL.md)
need owner fixes before landing.

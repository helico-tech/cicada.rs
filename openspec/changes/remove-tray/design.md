# Design

The owner ruled the tray a design mistake on 2026-11-28 ("No Tray, No Inspector"). `cicada-tray` was published in
0.25.0 (ADR 0074) and got more work in the unreleased 0.26.0 (Settings window, `tray.toml`, Stop Now). This change
removes it and everything made only for it before 0.26.0, as `remove-inspector` did for the inspector. The picks are
mine, under the owner's A1.

## Decisions

1. **Delete the crate and its example.** `crates/cicada-tray` (the model, `appkit`, settings, `tray_file`, `turns`, the
   tests) goes, with its workspace member and dependency in `Cargo.toml`, `examples/menu-bar-worker.rs` and its
   `[[example]]` entry, and the lock file entries that only it pulled in (the AppKit bindings). 0.26.0 publishes no
   `cicada-tray`; a project that uses it stays on 0.25.0 or drops it. This is **BREAKING** for those projects.
2. **What goes with the tray, item by item.** The rule: an item goes when it was added for the tray and nothing outside
   `cicada-tray` and its own tests uses it. When `cicada-app` itself still uses an item, only the `pub` export made for
   the tray goes, and the item stays private. The verdicts (design review 1):
   - **Goes:**
     - `App::on_worker_ready`, `WorkerReady` and `OnWorkerReadyFn` (published in 0.25.0 for the tray).
     - `StopNow`, the handle `WorkerReady` carries (unreleased).
     - `Worker::end_grace` in `crates/cicada` (unreleased, from `worker-stop-now`). The worker's own stop path keeps
       its grace period as before.
   - **Goes too (code review 1):** the config-file layer the tray's Settings window added (`ContextFile`,
     `ContextEntry` and the `Context` alias, the writer lock `lock_next_to`, symlink pinning, the refusal of config
     paths ending in `.lock`, `/` or `/.`, `check_server_url`), and `App::type_names` (0.25.0, made for the tray;
     BREAKING). `config.rs` and `config_command` go back to their 0.25.0 form, keeping only later changes that were
     not made for the tray.
   - **Stays:** `Stopping` and `App::node_config_for`.
   - Removing `on_worker_ready` and `WorkerReady` is **BREAKING** for `cicada-app` hosts that used them, not only for
     tray users. The CHANGELOG names it, and the upgrade guide gets a step.
   - Not taken: keeping the removed items as general API. Each was shaped by the tray's needs, and the owner wants
     nothing left of it. A later need gets its own change.
3. **The reserved config name `tray.toml` goes.** `config.rs` no longer refuses a config path named `tray.toml`; the
   refusal of names ending in `.lock` (the lock files) stays. Its test changes accordingly. (Code review 1: the
   `.lock` refusal goes too, with the config-file layer of decision 2.)
4. **Scripts.** `scripts/ci/dependency-trees.sh` drops `cicada-tray` from its crate lists and its header comment.
   `scripts/test_status.py` uses `tray` only as a sample change and crate name; it is renamed to a neutral name
   (`otel`, `cicada-otel`) so no script names the tray. The gate's feature builds name no tray (already true after
   `remove-inspector`).
5. **The change loop's GUI rules go.** No GUI is left, so the following go too:
   - the "GUI changes" section of `.claude/skills/change-loop/SKILL.md`, and its other GUI mentions (a GUI change in
     Describe, `Boards:` in Build, departures in "When the builder reports", the board check in Land);
   - the two GUI rules in `openspec/config.yaml`;
   - the `change-loop` spec's three GUI requirements;
   - its scenario "A placement change and a tray change", renamed to name other crates.

   The builder's brief (`builder.md`) and the review briefs lose their board steps too.
6. **Specs and ADR.**
   - `tray` and `menu-bar-tray` are removed whole (`retire_capabilities: true`).
   - `remote-workers` loses "A worker over HTTP hands its host Stop Now" and "A stop's grace period can end early".
   - ADR 0082 supersedes ADR 0074. ADR 0074's Status names it, and ADR 0078's sentence that the tray stays is
     corrected by a Status line pointing to 0082. The index rows follow.
7. **CHANGELOG.** The unreleased 0.26.0 entries for the tray go (Settings window, `tray.toml`, Stop Now, menu rows). A
   Removed line under 0.26.0 names `cicada-tray` and the `cicada-app` items, with the way out (stay on 0.25.0).
8. **Archived changes and tags stay.** History is not rewritten.

## Docs this breaks

These are owner fixes before landing (the docs session; Docs: blocked):
- `README.md`: the crate table row.
- `AGENTS.md`: the map row for `crates/cicada-tray`.
- `docs/architecture.md`: the `cicada-tray` row.
- `docs/README.md`: the menu bar route (its anchor fails the link check).
- `docs/architecture.md`: also the text on `end_grace` and `StopNow` (around line 377).
- `docs/guide/core.md`: the text on `end_grace` (around line 327).
- `docs/guide/app.md`:
  - "A menu bar worker", "Menu bar app on macOS" and the tray doctest block in `AppGuideDoctests`;
  - "When the worker is ready" with its doctest (`on_worker_ready`, `StopNow`);
  - the `tray.toml` lines (around 402).
- `AGENTS.md`: also the `openspec/` row's sentence on mockup boards.
- `docs/how-to/install.md`: the menu bar worker row.
- `docs/how-to/upgrading.md`: the `tray.toml` sentence and the 0.26.0 tray steps; steps for leaving `cicada-tray` and
  for hosts that used `on_worker_ready`.
- `skills/cicada/SKILL.md`: the crate list in its description and the menu bar route at line 107.

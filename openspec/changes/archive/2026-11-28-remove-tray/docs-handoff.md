# Docs handoff for remove-tray

Version: 0.26.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

The tray is gone (ADR 0082, superseding ADR 0074). **BREAKING**:

- `crates/cicada-tray` and `examples/menu-bar-worker.rs` are deleted; 0.26.0 publishes no `cicada-tray`. A project
  that uses it stays on 0.25.0 or drops it; without it, run `cicada worker` as a process and control it with `cicada`.
- `cicada_app::App::on_worker_ready` and `cicada_app::WorkerReady` (published in 0.25.0) are removed, with the
  unreleased `cicada_app::StopNow` and `cicada::runtime::Worker::end_grace`. A worker's stop keeps its grace period and
  cancel timeout as before 0.26.0; nothing ends the grace period early.
- Code review 1: the config-file layer the tray's Settings window added goes too. `crates/cicada-app/src/config.rs`
  and the `cicada config` commands are back to their 0.25.0 form: no `ContextFile`, `ContextEntry`, `Contexts` or
  `check_server_url`; `config set-context` and `use-context` take no `<config>.lock` and work on any file system; no
  config path is refused for ending in `.lock`, `/` or `/.` (nor `tray.toml`); parse errors are as in 0.25.0. Writes
  still replace the file's comments, preserve symlinks and set Unix permissions to 0600, as in 0.25.0.
- `cicada_app::App::type_names` (0.25.0, made for the tray) is removed. **BREAKING.**
- Stays: `Stopping` (`App::task`), `App::node_config_for`, the terminal UI.

Proof: `crates/cicada-app/src/config.rs` and `operator.rs` equal `v0.25.0`; `type_names_follow_host_call_order` in
`crates/cicada-app/tests/app.rs` is removed; the tests of `end_grace`, `StopNow` and `on_worker_ready` are removed.
`CHANGELOG.md` has the Removed lines.

## 1. Crate tables and maps

**Where.** `README.md`, the crate table (`| An in-process HTTP worker for a menu bar | cicada-tray | ...`);
`AGENTS.md`, the map row `crates/cicada-tray`; `docs/architecture.md`, the crate table row `cicada-tray`;
`docs/how-to/install.md`, the row `Run a menu bar worker`; `docs/README.md`, the row
`Control an HTTP worker from a menu bar`.
**Text.** Delete each row. No replacement.
**Caveats.** None.

## 2. `AGENTS.md`, the `openspec/` row

**Where.** `AGENTS.md`, map row `openspec/`.
**Text.** `Specs, changes in progress and finished changes`; drop "a GUI change keeps its mockup boards in its own
`mockup/` folder with a `SOURCE.md`, archived with it". The change loop's GUI rules are removed (decision 5).

## 3. App guide: the worker-ready hook

**Where.** `docs/guide/app.md`, `A worker over HTTP`, the paragraph `When the worker is ready.`, its doctest block
(`use cicada_app::{App, StopNow};`, compiled by `AppGuideDoctests`) and the paragraph after it on `stop_now.now()`.
**Text.** Delete the paragraph, the block and the paragraph after it. If the guide should still say where the types a
worker runs come from, one sentence: "`App::type_names()` lists every type the app hosts; `--types` or
`CICADA_TYPES` picks the ones a worker runs."
**Caveats.** None for users of 0.25.0 beyond the upgrade step (item 7).

## 4. App guide: the menu bar sections

**Where.** `docs/guide/app.md`, `A menu bar worker` (with its `cicada_tray` doctest block of `AppGuideDoctests`) and
`Menu bar app on macOS` (with the Settings window, `tray.toml`, `ContextFile` for hosts and the `.app` bundle notes),
up to `Command line and terminal UI`.
**Text.** Delete both sections whole.

## 5. App guide: the config lock

**Where.** `docs/guide/app.md`, `Server and credentials`, the paragraph `From 0.26.0, config set-context and config
use-context take a lock`.
**Text.** "...while they write, so two writers keep each other's changes; readers take no lock, and the lock covers
one machine. ... A config path whose name, or whose symlink target's name, ends in `.lock`, in any letter case, is
refused, and so is one that ends in `/` or `/.`." (drop the link to the menu bar app and `tray.toml`).

## 6. `end_grace` in the core guide and architecture

**Where.** `docs/guide/core.md`, `Run actors in a worker`; `docs/architecture.md`, the worker `Life cycle` bullet.
**Text.** Core guide: "`stop()` gives running turns the grace period and then cancels them. A turn that ignores
cancellation is left behind after the cancel timeout." (drop the `end_grace` sentences). Architecture: drop from
"`end_grace` ends the grace period early" to "once its stop has set `Stopping`."

## 7. Upgrading to 0.26.0

**Where.** `docs/how-to/upgrading.md`, `Upgrade to 0.26.0`.
**Text.** Replace the `WorkerReady` paragraph with:
"0.26.0 publishes no `cicada-tray`. A project that depends on it stays on 0.25.0, or removes the dependency and runs
`cicada worker` as a process, controlled with `cicada`. `App::on_worker_ready` and `WorkerReady` are removed: delete
the calls. `App::type_names()` still lists the hosted types."
In the config paragraph, "they refuse a config path ending in `.lock`, or ending in `/` or `/.`" (drop `tray.toml`).
**Caveats.** Nothing replaces Stop Now: a worker over HTTP drains for its grace period at a stop.

## 8. The consumer skill

**Where.** `skills/cicada/SKILL.md`: the description (`cicada-tray` in the crate list, and "control an HTTP worker
from a tray") and the route row `A menu bar worker: connect by context, drain, stop now and observe turns`.
**Text.** Drop `, cicada-tray` and `, control an HTTP worker from a tray`; delete the row.

## 9. The config lock and refusals (code review 1)

**Where.** `docs/guide/app.md`, `Server and credentials`, the paragraph `From 0.26.0, config set-context and config
use-context take a lock on <file>.lock`.
**Text.** Delete the paragraph. The paragraph before it ("Writes replace the file's comments, preserve symlinks and
set Unix permissions to 0600.") is the 0.25.0 text and stays true.

## 10. `App::type_names` (code review 1)

**Where.** `docs/guide/app.md`, the end of `A worker over HTTP` (`App::type_names() lists every type the app hosts`);
`docs/how-to/upgrading.md`, `Upgrade to 0.26.0`.
**Text.** App guide: "`--types` or `CICADA_TYPES` picks the types a worker runs; by default it runs every type the app
hosts." Upgrade guide: replace "`App::type_names()` still lists the hosted types." with "`App::type_names` is removed
too: keep the list of types you pass to `App::host` yourself." Delete the paragraph that starts "`cicada config
set-context` and `use-context` now lock `<config>.lock`": 0.26.0 changes nothing in `cicada config`.
**Caveats.** None.

## Blocking

Items 1 to 8 are integrated: the owner prepared them in commit `aa337f81` of the branch `docs` (`README.md`,
`AGENTS.md`, `docs/architecture.md`, `docs/how-to/install.md`, `docs/README.md`, `docs/guide/app.md`,
`docs/guide/core.md`, `docs/how-to/upgrading.md`, `skills/cicada/SKILL.md`), folded into the commit that deletes the
crate.

Items 9 and 10 (code review 1) are integrated: the owner prepared them in commit `068d9522` of the branch `docs`
(`docs/guide/app.md`, `docs/how-to/upgrading.md`), taken from the tip `e0955f92`, whose two files equal it, and
folded into the commit that removes the config-file layer and `App::type_names`. The other seven paths equal
`aa337f81`; these two equal `e0955f92`. No check failed on them before: they described removed code.

## Status

Ran on the builder's head after code review 1, with both owner fixes: `cargo test -p cicada-examples --doc` (53
passed), `--test docs` (11 passed), `--test skill` (18 passed), `cargo fmt --all --check`, `cargo clippy --workspace
--all-targets -- -D warnings` (clean), `cargo test --workspace --no-fail-fast` with PostgreSQL (3794 passed, 0
failed) and `openspec validate remove-tray --strict` (valid). All prose above is written by the owner; none is left to
write.

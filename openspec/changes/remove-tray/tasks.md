# Tasks

Normal lane, **BREAKING**, in the unreleased 0.26.0. Follow `design.md`; the specs are the REMOVED deltas of `tray`,
`menu-bar-tray`, `remote-workers` and the `change-loop` delta; ADR 0082 is committed with the change. Docs owned by the
docs session break (design, "Docs this breaks"): report `Docs: blocked` with the failing checks; never edit them.

- [x] 1. **Delete the crate and its example.** `crates/cicada-tray`, its workspace member and dependency,
  `examples/menu-bar-worker.rs` and its `[[example]]`, and the lock entries only it pulled in (decision 1). Verify:
  `cargo build --workspace`; `cargo tree --workspace | grep -c cicada-tray` gives 0.
- [x] 2. **`cicada-app` and `cicada`.** Remove `App::on_worker_ready`, `WorkerReady`, `OnWorkerReadyFn`, `StopNow` and
  `Worker::end_grace` with their tests; make `ContextEntry`, `ContextFile`, `Contexts` and `check_server_url` private
  (no `pub use`; drop what becomes unused, such as `Contexts::host`, if nothing inside uses it); keep `Stopping`,
  `App::node_config_for` and `App::type_names`; drop the `tray.toml` refusal in `config.rs` and change its test to the
  `.lock` names only (decisions 2 and 3). Verify: `cargo test -p cicada-app`, `cargo test -p cicada`,
  `cargo check -p cicada-app --features tui`.
- [x] 3. **Process and scripts.** Remove the GUI rules from `.claude/skills/change-loop/SKILL.md`, `builder.md` and the
  review briefs in `.claude/skills/review-loop/`, and the two GUI rules from `openspec/config.yaml`; drop
  `cicada-tray` from `scripts/ci/dependency-trees.sh`; rename the sample `tray` change and crate in
  `scripts/test_status.py` to `otel` / `cicada-otel` (decisions 4 and 5). Verify:
  `python3 -m unittest discover -s scripts -p 'test_*.py'`; `bash scripts/ci/dependency-trees.sh`.
- [ ] 4. **CHANGELOG and handoff.** Remove the unreleased 0.26.0 tray entries and add a Removed line with **BREAKING**
  for `cicada-tray`, `on_worker_ready`/`WorkerReady`, `StopNow` and `Worker::end_grace` (decision 7). `docs-handoff.md`
  lists the docs of "Docs this breaks" as blocking, with the failing checks. No edit to docs-owned files. Verify:
  `cargo test -p cicada-examples --doc`, `--test docs`, `--test skill`; report `Docs: blocked`.
- [ ] 5. **Finishing checks.** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets`,
  `cargo test --workspace` (after the owner fixes are integrated), `openspec validate remove-tray --strict`, commit,
  then `python3 scripts/gate.py run`.

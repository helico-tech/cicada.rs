# Tasks

Normal lane, **BREAKING** (`AGENTS_VERSION` 4). Version: `python3 scripts/status.py`'s `release:` line; when it names
an unreleased patch version, or nothing is unreleased, this change opens or renames it to the next minor version
(0.38.0 after 0.37.1) and writes the section's summary. Follow `design.md`; the spec is `specs/agent-run`.

- [x] 1. **`forget` before the container.** Decisions 1 and 2: the step as the last one of the three paths (missing
  secret; permit not granted; place not granted, after `release(PERMIT)` or after `place`), its saved result, a failed
  remove logged at `warn` with the run's address and named in `outputs`. Verify: the pool, secret and failed-remove
  tests of the Tests section; `cargo test -p cicada-agents --test run`.
- [x] 2. **Ends that name their key.** Decisions 1a and 5: `outputs` on the `container` end inside `decide`, and on
  the `outputsUnavailable` end. Verify: the container-not-made and store-cannot-answer tests; `end.rs`'s
  `the_containers_end_decides_first` changed to the new `outputs`.
- [ ] 3. **`forget` in the cleanup.** Decision 3: last in `on_cancel` when `setup` is saved and no `start`, a failure
  logged and the cleanup ending well. Verify: the cancel tests (waiting for a permit, between door and start, after the
  start, a failed remove) and the run failed for good before its container.
- [ ] 4. **`AGENTS_VERSION` 4.** Decision 4: the constant, its rustdoc, the contract snapshots recorded again
  (`CICADA_UPDATE_CONTRACTS=true`), and the replays of a 0.37.0 main and cleanup journal through to `forget`. The tests
  that assert an exact journal and `the_run_and_its_container_have_their_contracts` change with it: a behaviour change.
  Verify: `cargo test -p cicada-agents --all-features`.
- [ ] 5. **Changelog, handoff and finishing checks.** The version's section as the header says, a **BREAKING** note
  with the upgrade (record the agent snapshots again; nodes of 4 take the types over), `Fixed` entries;
  `docs-handoff.md` as the Breakage section says. `cargo fmt --all --check`; `cargo clippy --workspace --all-targets
  -- -D warnings`; `cargo test -p cicada-agents --all-features`; `cargo test -p cicada-examples`; `RUSTDOCFLAGS="-D
  warnings" cargo doc -p cicada-agents --no-deps`; `bash scripts/ci/feature-builds.sh`; `openspec validate
  run-record-not-started --strict`; E2E class `AgentRunDockerTest`. Commit.

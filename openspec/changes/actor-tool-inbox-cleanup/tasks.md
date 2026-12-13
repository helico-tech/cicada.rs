# Tasks

Normal lane. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (amend its
`ActorTools` entry under `Added`). Follow `design.md`; the spec is `specs/agent-run`.

- [x] 1. **The setup on its own task.** Decision 1 in `ActorTools::call`, the panicked or cancelled task's text, the
  rustdoc's crash gap. Verify: the dropped-call test of the Tests section; `cargo test -p cicada-agents --test
  actor_tools`.
- [x] 2. **A failed read said.** Decision 2 in `ActorTools::wait`, and the rustdoc paragraph "A call." naming the new
  text. Verify: the undecodable-state test with a stand-in inbox type, and the silent-target test.
- [x] 3. **Changelog, handoff and finishing checks.** The `Added` entry amended; `docs-handoff.md` as the Breakage
  section says. `cargo fmt --all --check`; `cargo clippy -p cicada-agents --all-targets --all-features -- -D
  warnings`; `cargo test -p cicada-agents --all-features`; `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents
  --no-deps`; `bash scripts/ci/feature-builds.sh`; `openspec validate actor-tool-inbox-cleanup --strict`. Commit.
  Decided in the loop: 0.37.0 was released first, so a `Fixed` section of 0.37.1 took the amended `Added` entry's place.

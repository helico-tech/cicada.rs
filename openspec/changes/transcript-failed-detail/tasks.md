# Tasks

Normal lane. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (add to its
section's `Fixed`). Follow `design.md`; the spec is `specs/agent-run`.

- [x] 1. **The kind, logged.** Decisions 1 to 3 in `route.rs`'s `failed` and its callers, and the rustdoc of
  `transcript_router`. Verify: the route tests of the Tests section; `cargo test -p cicada-agents`.
- [ ] 2. **Changelog, handoff and finishing checks.** A `Fixed` entry; `docs-handoff.md` as the Breakage section says.
  `cargo fmt --all --check`; `cargo clippy -p cicada-agents --all-targets --all-features -- -D warnings`; `cargo test
  -p cicada-agents --all-features`; `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents --no-deps`; `openspec
  validate transcript-failed-detail --strict`. Commit.

# Tasks

Normal lane, not breaking. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (0.40.0,
opened by `door-price-tiers`); add to its section. Follow `design.md`; the specs are in `specs/`. Decision 2's check
is done (by the change loop); there is nothing to replay.

- [x] 1. **The sum** (`cicada-sandbox`). Decision 1 in `ClaudeCodeParser::result`. Verify: the scenarios of
  `specs/sandbox-events`, each asserting the event and `parser.end(..).usage`; the recorded streams' tests.
- [x] 2. **Changelog, handoff and finishing checks.** The CHANGELOG line and `docs-handoff.md` as the Breakage section
  says. `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test -p
  cicada-sandbox --all-features`; `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-sandbox --no-deps`; `openspec
  validate run-usage-whole-run --strict`. Commit.

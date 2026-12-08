# Tasks

Fast lane (tests only). Version: none (no library change; no changelog line). From two flaky failures seen by the
0.32.0 builders on 2026-12-08.

- [x] 1. **Wait for the node row.** In `crates/cicada-app/tests/app.rs`, the two tests named in the proposal, and any
  other test there that reads `ActorClient::nodes()` right after a start, wait with `eventually` (from `tests/common`)
  until the list holds the node before they assert on it. No change outside `tests/`. Verify: `cargo test -p
  cicada-app --test app` passes, and passes 20 times in a row with the machine under load (for example with
  `cargo test --workspace` running beside it); say how it was checked.
- [x] 2. **Handoff.** `docs-handoff.md` saying no user prose is needed. Verify: the file exists.
- [x] 3. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy --workspace --all-targets`;
  `cargo test -p cicada-app --all-features`; `openspec validate app-tests-wait-for-node --strict`; commit.

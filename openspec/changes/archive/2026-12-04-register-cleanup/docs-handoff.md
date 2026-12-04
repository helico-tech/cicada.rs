# Docs handoff for register-cleanup

Version: 0.30.2. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

None for users. An internal refactor in `cicada`: a node's start-up and `TestActorsBuilder::register` now register a
contract through one private helper, with the same problems and texts as before. And the module comment of
`crates/cicada-actors/tests/dead_letters.rs` is wrapped at 120 columns. No public item, error, message, guarantee or
example changes, so no guide, README or guarantee row needs new prose. The `0.30.2 — unreleased` section of
`CHANGELOG.md` holds the one internal line.

## Blocking

None.

## Status

Passed: `cargo fmt --all --check`; `cargo clippy -p cicada -p cicada-actors --all-targets --all-features -- -D
warnings`; `cargo test -p cicada --all-features` with PostgreSQL (1945 passed); `cargo test -p cicada-actors --test
dead_letters` (23); `cargo check -p cicada` with no feature and with each feature alone; `cargo test -p cicada-examples
--test docs` (11) and `--test skill` (18); `openspec validate register-cleanup --strict`. No prose is proposed or
needed.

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

`cargo test -p cicada --all-features` with PostgreSQL passed; `cargo test -p cicada-examples --test docs` passed. No
prose is proposed or needed.

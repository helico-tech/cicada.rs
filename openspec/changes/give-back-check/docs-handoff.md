# Docs handoff for give-back-check

Version: 0.33.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

Built next to `actor-last-turn`, which shares the `0.33.0` section of `CHANGELOG.md`.

## What changed

`Cleanup::give_back(id)` (`cicada-actors`) checks that the main entry `id` is a request to a permit or placement pool
before it looks for a main `{id}:release`. A main entry `id` that is no such request (a step, a sleep, a send to
another actor) now fails the turn for good also when the main journal holds an `{id}:release`; before, that case
returned `Ok` and hid the bug in the cleanup code. A run of a real take is unchanged: a main release still gives
nothing. No public signature, wire format, schema, contract or guarantee changes.

The guide's text already matches: `docs/guide/actors.md`, `Flows`, the paragraph on `give_back` says "`release` and
`give_back` pair only with a `take_*` step of the same `id`". It asks for no prose there.

Proved by `give_back_of_a_main_entry_that_is_no_take_fails_for_good_with_or_without_a_release` in
`crates/cicada-actors/tests/permits.rs`. The other tests of the change (`flow_request.rs`, `placement.rs`) and the
rustdoc of `cicada-containers` and `FolderOutputStore` change nothing users see in the guides.

## 1. Upgrade to 0.33.0, a misused `give_back`

**Where.** `docs/how-to/upgrading.md`, `Upgrade to 0.33.0` (opened by this batch; add the heading if it is not there).

**Text.** A flow cleanup's `give_back(id)` of a main entry `id` that is no `take_permit` or `take_place` now fails the
turn for good also when the main journal holds an `{id}:release`; before, it returned `Ok`. A run of a real take is
unchanged. A cleanup in progress that replays such a misused `give_back` fails for good after the upgrade and its run
stays `cancelling`: fix the cleanup code, deploy it, then send the run a public `Continue`.

**Caveats.** Only misused code is affected; correct code sees no change. The run does not end on its own: it stays
`cancelling` until the fixed code runs after a `Continue`.

## Blocking

None. No doctest, link, guarantee row or skill route changes.

## Status

`cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets -- -D warnings` and `cargo clippy -p
cicada-actors -p cicada-containers --all-targets --all-features -- -D warnings` clean; `cargo test -p cicada-actors
--all-features` 965 passed; `cargo test -p cicada-containers --all-features` 387 passed; `cargo test -p
cicada-examples --doc` 77, `--test docs` 11, `--test skill` 18 passed; `cargo test --workspace` with PostgreSQL 4,310
passed, 0 failed; `openspec validate give-back-check --strict` valid. All text above is proposed; no protected prose
was written.

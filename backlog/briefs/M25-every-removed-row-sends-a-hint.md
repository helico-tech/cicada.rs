# M25 — Every removed row of a projection sends a hint

Source: found by the reviewer of M06 on 2026-12-26, by reading the code; not reproduced.
Read first: `crates/cicada-core/src/projection/runner.rs`, `take`, `do_pending` and `find_types`; ADR 0124.

## Problem

A screen that follows `/projections/{name}/changes` keeps showing a row that is gone, in two cases:

- The contract of a type changes so that `takes` refuses it. Its old rows stay until its actors are deleted. Deleting
  one removes the rows, but sends no `Changed`, because the type is known and is no source any more.
- An actor is deleted and its type removed before the runner handles the hint of the delete, which is then dropped.

`docs/guide/http.md` and the doc of `DeclaredProjection::changes` promise a hint for a deleted source. Beside it, a type
whose `takes` panics or whose contract cannot be read logs the same warning on every scan, each minute.

## Change

- A delete that may have removed rows sends its hint, whether the type is a source now or not. A hint that was not
  needed is allowed.
- The warning about a type comes once per type and contract, not on each scan.

## Done when

- [ ] A test for each of the two cases that fails before the change, on virtual time.
- [ ] A test: two scans of a type whose `takes` panics log one warning, and a changed contract logs again.
- [ ] A type that never was a source of a projection sends it no hint.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada-core --all-features
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

Removing the rows of a type that is refused before its actors are gone.

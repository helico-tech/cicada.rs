# M24 — The archiver sees a container that was made again

Source: found by the builder of M18 on 2026-12-26, by reading the code; not reproduced.
Read first: `crates/cicada-containers/src/archive/mod.rs`, `Rounds`; containers.md in `backlog/design/management-api/`,
What the stock server needs.

## Problem

The `LogArchiver` remembers by name which containers it has read to their end (`Rounds::done`), and forgets a name when
a round does not find it. A container that is removed and made again under its name between two rounds is still in that
set, so its log is not copied while it runs, only when the job collects it at its end. If the container is lost before
that, its log is lost too. With M22 the stock server runs an archiver.

## Change

- The archiver knows a container by what differs between two of one name, such as its id or its start time as the
  runtime reports it, and not by its name alone.
- Look at one race too, which the reviewer of M18 named and nobody has checked: a copy of the old container that is
  still under way when the job empties the store for the new one (M18) must not write old lines after it. Fix it, or
  say in the report why it cannot happen.

## Done when

- [x] A test with `FakeRuntime` that fails before the change: a container is read to its end, removed and made again
      under its name within one interval; the next round copies the lines of the new one while it runs.
- [x] The race has a test, or the report says why it cannot happen.
- [x] A test: a container that ended and is still there is not read again each round.

## Check

```sh
cargo test -p cicada-containers --all-features
cargo test -p cicada-agents
```

## Out of scope

The store that a new job starts with (M18), any route.

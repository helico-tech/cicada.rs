# M10 — The pools say since when a request waits or holds

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: flows.md, The ready-made actors.

## Problem

The state of a permit or placement pool shows who holds and who waits, and not since when. A UI cannot say how long a
run has been in the queue.

## Change

- An optional `since` in `PermitHolder`, `WaitingRequest`, `PlacementHolder` and `PlacementAsk`: the store time of the
  turn that granted or queued it. Entries from before have none.
- `DiscardAll { before? }` in the dead-letters actor, as nothing clears its letters at once today.
- The versions of all three contracts go up, and `docs/reference/contracts` is written again. Without it a node does
  not start on a store that has the old contract.
- The TypeScript package exports typed references of the ready-made actors, made by its own generator from
  `docs/reference/contracts` and checked for drift.

## Done when

- [ ] Tests on virtual time: `since` of a holder that waited first is the time of its grant, and a state without the
      field still decodes.
- [ ] A test: `DiscardAll` with `before` clears only the older letters, and without it all.
- [ ] A test: a node starts on a store that holds all three actors with their old contracts, and they keep their
      entries.
- [ ] A test: a TypeScript script sends `Resize` to a permit pool with a payload that the compiler checks.
- [ ] `docs/guide/actors.md` and `docs/guide/typescript.md` say it, with an example.

## Check

```sh
cargo test -p cicada-actors --all-features
(cd typescript && npm run gen && npm run check && npm test)
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

Routes of the pools' own.

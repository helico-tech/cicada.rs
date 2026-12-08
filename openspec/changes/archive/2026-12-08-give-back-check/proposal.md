# Proposal

## Why

The owner chose to look at a shared piece for the armed polls after v0.31.0 (G2 A, 2026-12-07). On 2026-12-08 Factory
dropped its subjects' poll, and the owner declined a public poll helper for Factory (J10 no). What was left were
Cicada's own polls, and the design found no piece worth building (`design.md`, decision 1): only the container actor
counts errors, backs off and gives up, and the other armed timers share a step of about ten lines whose state fields
differ by contract. So the change takes the small findings of the 2026-12-08 reviews instead, among them one bug:
`Cleanup::give_back` returns `Ok` for a main entry `id` that is no request to a pool when the main journal holds an
`{id}:release`, where it must fail the turn for good. Renamed from `poll-helper` to say what it does.

## What Changes

- `Cleanup::give_back` checks that the main entry `id` is a request to a permit or placement pool before it looks for
  a main `{id}:release` (`crates/cicada-actors/src/flow/pools.rs`).
- Tests for gaps the reviews found: `cancel_flow` of a main request that named an existing run; a repeated
  `start_child_in` keeping the run's state and route; the placement pool's `Release` naming the answer's holder.
- Rustdoc and comments: prose lines over 120 characters in `cicada-containers`, `lib.rs` line 7 among them; the locks
  of `FolderOutputStore`, which guard values on one root only when their roots are written the same; the module doc of
  `tests/placement_duplicate.rs` on the log capture; the doc comment of the permit pool's "two calls at once" test,
  which names the conformance test of S3 for the SQL stores' create race.

## Out of scope

- A shared poll piece, public or crate-private; the polls stay as they are (`design.md`, decision 1).
- A reader for "has the main journal's wait `id` closed?" (`FlowState::closed_wait`): dropped, as Factory said on
  0.32.1 that it does not need it (2026-12-08); not built unless someone asks again.
- A topic that creates its subscribers by a key from the message (declined, G1 A, 2026-12-07: Factory's inbox actor
  is a few lines and holds Factory's own rules).
- Changing the container actor's behaviour.

## Order

After `actor-last-turn`. Before `app-blank-token`.

## Impact

Crates: cicada-actors, cicada-containers.

A fix of `Cleanup::give_back` for a misused `id` (a delta of the `flows` spec), tests, and rustdoc. No public
signature, wire format, schema or actor contract changes; `cicada-containers` changes only in rustdoc.

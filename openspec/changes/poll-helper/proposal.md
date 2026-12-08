# Proposal

## Why

The container actor keeps a container in line with one armed poll: it arms it, re-arms it, backs off on errors and
gives up after a limit (ADR 0057). Factory copies that bookkeeping to keep a GitLab note and a Jira comment in line
the same way (its design `subject-actors.md`). Three copies of retry logic drift apart. The owner chose to look at a
shared piece after v0.31.0 (G2 A, 2026-12-07). On 2026-12-08 Factory dropped its subjects' poll, and the owner declined
a public poll helper for Factory (J10 no); what is left is Cicada's own five hand-written polls.

## What Changes

To decide in the change loop: a small public piece in `cicada-actors` for one armed poll (arm, re-arm, back-off, give
up), used by the container actor, if one fits without bending it.

## To decide

- Whether it fits: the container actor's poll is tied to its goal and its Docker calls; the shared part may be only
  the timer and the error count.
- Its shape: a state struct with methods a host calls from its `handle`, or a helper over `Turn`.
- Its place: `cicada-actors`, which `cicada-containers` depends on already.

## Small findings

- From the code review of `folder-output-store` (2026-12-08): `crates/cicada-containers/src/lib.rs` line 7 is 190
  columns wide (rewrap to 120); the rustdoc of `FolderOutputStore` says its locks guard store values on the same path
  as written (a `..`, a link or another letter case on a case-insensitive file system gives separate locks).

- From the code review of `flow-pool-steps` (2026-12-08): the "Not a child" scenario of `cancel_flow` has no test for
  a named target that existed; repeating `start_child_in` keeping the run's state and route has no test; `give_back`
  (`crates/cicada-actors/src/flow/pools.rs` about lines 259-262) looks for a main `{id}:release` before it checks that
  `id` is a pool request, so a misused `id` with such an entry returns `Ok`; the test that `Release` names the answer's
  ID covers only the permit pool.

- From the code review of `pool-ensure` (2026-12-08): the module doc of
  `crates/cicada-actors/tests/placement_duplicate.rs` can say that a later test there that sets a probe timeout must
  turn the log capture on too (tracing-core caches per process whether a log line is wanted); the "two calls at once"
  test of `ensure` runs on the in-memory store only, so the SQL stores' create race rests on their own tests.

- From Factory on 0.32.0 (2026-12-08), optional and not blocking: a reader for "has the main journal's wait `id`
  closed?", such as `FlowState::closed_wait(&self, id) -> Option<&JournalEntry>` (main journal only) or
  `JournalEntry::is_closed()`. `FlowState::at` also times an open wait, and `selected_reply` counts a reply that only a
  cleanup wait selected, both by design; Factory keeps a 4-line reader of its own. Needs the owner's yes.

## Out of scope

- A topic that creates its subscribers by a key from the message (declined, G1 A, 2026-12-07: Factory's inbox actor
  is a few lines and holds Factory's own rules).
- Changing the container actor's behaviour.

## Order

After `actor-last-turn`. Before nothing.

## Impact

Crates: cicada-actors, cicada-containers.

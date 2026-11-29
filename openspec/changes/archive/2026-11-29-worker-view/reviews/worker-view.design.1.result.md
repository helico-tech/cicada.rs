Verdict: not yet

## Blocking

1. **Failed write has no scenario or test.** The spec says "A failed write SHALL not fail the lease"; design Tests have nothing for it. Add a scenario (a backend whose `record_worker` fails: the lease still returns its turns) and its runtime test, with a wrapper as in `tests/runtime/lease.rs`.
2. **Throttle race breaks the SHALL.** Design 2 keeps "the last successful write", so two concurrent requests of one worker (polling and `run_due_turns`) both pass the check and both write. Decide: claim the slot before the write; on failure restore the old entry (retry next poll) or keep it (wait 10 s).

## Notes

- A worker full for over a day (long container jobs) sends no lease request; another worker's write prunes its row while it holds leases. Spare owners with a valid lease, or name it in the handoff.
- The write comes after `sent` and before the claim, so a slow write eats the conservative deadline. Accept that in the design, or record after the claim.
- `NodeHealth` and `NodeView.status` rustdoc ("under 30 s") no longer fit workers. `WorkerInfo.running_turns`: `Vec<RunningTurn>` like `NodeInfo`, or a count like the spec?
- ADR 0084 is the first "Proposed for" status; a task must flip it to Accepted on landing.
- Handoff: `poll_interval` over ~20 s reads `suspect` while healthy; a worker id equal to a node id (`apply_to_worker` defaults to the host's `node_id`) merges their turns; `docs/architecture.md:373` is stale too.

## Questions for the owner

- Q1: worker ids are random by default, so each restart leaves a dead row for a day. Accept (my pick), or a stable default id for `worker --server` later?

## Not checked

No build or tests. ADRs 0040/0048 read only at the amended lines. E2E class and in-memory store not checked.

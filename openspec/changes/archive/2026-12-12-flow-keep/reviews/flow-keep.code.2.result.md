Verdict: fix needed

## Blocking

1. `openspec/changes/flow-keep/docs-handoff.md`, section 3, last sentence of its Text ("runs that ended before do not
   remove themselves: delete them once"), and `CHANGELOG.md` line 20 ("runs that ended before this release stay:
   delete them"). Round 1's hazard survives here. That set includes a child that a still-running flow requested
   (`request_flow(Target::child)`) and that ended before 0.35. Deleting it makes the parent's `cancel_flow` send fail
   its commit, so the parent stays cancelling (rustdoc of `cancel_flow`, `flow.rs` ~3155). Section 1 now skips such
   runs; section 3 and the changelog do not. Fixed: both say to skip runs whose `reply.run` is set, or point to
   section 1's procedure.

## Notes

1. Section 1 and "What changed" put `start_in` under "started by a host". It starts an independent run from an
   actor's turn, without a caller. The effect (it removes itself) is right; only the label is off.
2. Section 1: "Any later send to such a run after its removal fails the sender's commit" holds only for a send
   without a create (`Target::existing`; a host's `send` gets `NoSuchInstance`). A send with a create
   (`FlowRun::start`, `start_in`, `Target::child` or `create`) makes a new run, as the caveat says.
3. Since round 1, main added "A flow written before keeps its hash" to the `FLOW_VERSION` paragraph of
   `docs/guide/actors.md` (~line 1302). With `FLOW_VERSION` 1 every flow's hash changes once in 0.35; the handoff
   names no edit there.
4. Rebase checked: the range-diff shows the code commits unchanged; commit 2 differs only in `CHANGELOG.md` and the
   version raises container-follow already made. Every version spot reads 0.35.0.

## Not checked

- I ran no tests. Workspace tests, clippy and `cicada-examples --doc` were not rerun after the rebase; I found no
  exhaustive `FlowState` or `FlowMsg` use in main's new docs or in `cicada-containers`.
- E2E, PostgreSQL and the HTTP worker.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

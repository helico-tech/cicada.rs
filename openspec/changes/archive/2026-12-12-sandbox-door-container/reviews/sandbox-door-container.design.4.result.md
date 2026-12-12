Verdict: not yet

## Blocking

B1. The run token is not journaled. Design, decision 3: "made at the `door` step and kept in the run's journal". `door` is a `Step::request`, whose entry saves neither message nor state (`JournalEntry::Send`, `crates/cicada-actors/src/flow.rs:713`); the flow replays from the top each turn, so a token made in `run` changes every turn. `sandbox-door-llm` must give the agent the door's token; a step added then gives runs already past `door` a token their door refuses. Fix: make it in a `step.run` (return it from `secret`, or a step `token`) and list the id.

B2. Decision 4 gates the door on `Setup.door` and `Resolved.llm`; the agent-run spec says "a `command` run SHALL have no door". A host's policy may give a `command` spec `llm`. Gate on the `claudeCode` harness too, with a test.

## Notes

1. "Any end the run's `doorStop` did not cause": say an end other than `stopped`. Does it replace `noEnd`, and an agent's `notStarted`, which callers retry?
2. Size: 5 tasks, three crates. The `--listen` name and the image target (cicada-sandbox, images) could be their own change, buildable beside `sandbox-network`.
3. E2E: the fake `claude` exits on its first 204, so the check "while it ran" races. Let it sleep a few seconds.
4. `R::TYPE` plus `.door` as a generic `const` needs a const join; one compiles under `forbid(unsafe_code)` (a const fn into a fixed buffer, `split_at`, `str::from_utf8`). Name the length cap, or add `Runs::DOOR_TYPE`.
5. Say how the `/in` tmpfs is writable by the door's user when `llm.image` is the operator's: `user` 10001 in the spec, or the tmpfs's uid or mode.

## Questions

None.

## Not checked

No build or tests; Docker's DNS for `door` on two networks; Docker's status for a create on a missing network (code: 404 is `Other`).

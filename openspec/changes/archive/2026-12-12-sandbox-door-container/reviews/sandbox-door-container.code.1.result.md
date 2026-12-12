Verdict: pass

## Blocking findings

None.

## Notes

1. `CHANGELOG.md:13`: the 0.37.0 summary still says the run's network has "Nothing else on it yet, so the agent still reaches no host". With this change the door is on that network, so the sentence contradicts the one the builder added at line 22. Reword it, for example: "only its door, which the agent does not use yet".
2. `CHANGELOG.md` (the run's `Added` entry) says end.rs has "the unit test of the same name". It does not: the unit test is `a_door_that_ended_by_itself_fails_a_run_that_did_not_complete` ("ended", not "ends"). The handoff names it correctly.
3. `crates/cicada-agents/src/run.rs:33-38`: the doc of `AGENTS_VERSION` still talks about "both types" and lists only the network for version 3. There are three types now, and 0.37.0 also adds the door's steps. The `AgentRun` rustdoc says "`remove` removes the container and its network". For a run with a door, the network now goes with the door's removal, because the last container of the run removes it.
4. Scenario "A door that ends by itself": no test checks that `changes` is kept. The other kept fields are checked. `..self` keeps it, so this is a gap in the test, not a bug.
5. `crates/cicada-agents/src/door.rs:79` is 121 columns. Two added lines in `e2e/README.md` (around lines 56 and 89) are well over 120.

## What I did not check

- I ran no tests, no E2E and no gate. The builder's report covers those.
- I read the code but did not prove these by running anything:
  - Without `runs.door()` hosted, a run waits 2 minutes.
  - In a cancel during `doorEnd`, the cleanup's wait on the door's request is accepted. It follows the same pattern as the existing wait on `start`.
  - Docker's DNS for the alias `door` and network removal when two containers race. The E2E covers these.
- Contract snapshot JSON beyond its diff.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

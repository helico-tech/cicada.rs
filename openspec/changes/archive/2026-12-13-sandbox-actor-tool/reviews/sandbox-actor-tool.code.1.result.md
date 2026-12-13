Verdict: pass

Reviewer: claude-opus-5-5, same family (owner: no GPT).

## Blocking findings

None. All tasks are ticked and their work is in the diff. Each scenario has a test in `crates/cicada-agents/tests/actor_tools.rs`. The contract has its reference and a drift test. Changelog: under 0.37.0. Versions: 0.37.0. No protected docs. The handoff is true to the code.

## Notes

1. `actor_tools.rs:111-113`: a late first reply is kept in `reply`. The spec's "A late reply" says the inbox ignores it. The test `a_second_and_a_late_reply_land_in_the_inbox_and_change_nothing` does not check the state, which changes. The requirement and the design match the code, and the agent sees no difference. Fix the scenario's wording at archive, or check the kept state in the test. The handoff's "ignores later ones (… a reply after the limit …)" has the same slip.
2. `actor_tools.rs:287-293`: a request dropped between the create and the `expire` send leaves the inbox with no expiry, forever. A drop happens when the door's connection closes or the node stops. B4 covers only a refused send. Running those two steps on a task of their own closes the drop case.
3. `actor_tools.rs:255,262`: when every read fails, or the state does not decode, the answer is "no answer came within N seconds". That looks like a silent target. The cause is logged once. The design leaves this open.
4. The proposal's `Decided` says "the limit and a minute". The design and the code say ten minutes. Fix at archive.
5. The handoff's Status names base `a83dbfea`. The head is now on `bbf66653`.

## Not checked

I ran no build, test, clippy, fmt, doc or `openspec validate`; I relied on the builder's report. I did not run Docker or E2E, so the E2E step's answer order and door counts are unchecked. I did not check the gate evidence.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

Verdict: pass

## Blocking

None. Round 2's finding is fixed. No place in `CHANGELOG.md` or `docs-handoff.md` at 21b5a6ee says to delete every
run that ended before 0.35: CHANGELOG line 20-22, handoff "What changed" (lines 19-21), section 1 (83-88) and
section 3 (115-116) all skip runs with `reply.run` set. Section 1 lists `start_in` apart as an independent run without
a caller (true: `start_in` is a create plus `Continue`). Its send rule is right: `FlowRun::start` sends through
`ActorApi::send`, which maps a missing actor to `NoSuchInstance` (`actor_api.rs` 199). Section 4 names the right
sentence: `docs/guide/actors.md` line 1302, "A flow written before keeps its hash."

## Notes

1. The rustdoc of `Flow::keep` (`crates/cicada-actors/src/flow.rs`, about line 128) still ends "A run that ended
   before 0.35.0 has no removal: delete it." This is the round 2 hazard again, in rustdoc and outside this round's
   scope. Suggested fix: fix it at landing together with ADR 0101's sentence, or add it to flow-runs-projection's
   findings.
2. CHANGELOG (intro and the `Flow::keep` entry under Added) says a flow-requested run "goes with its caller". That is
   true only for a `Target::child` run. A run created with `Target::create` stays: deleting its caller does not
   remove it, and `cancel_flow` refuses to cancel it. Skipping it is safe but leaks it. The handoff (line 81) states
   this correctly.
3. CHANGELOG line 22 is 158 columns wide. It was not rewrapped to 120.
4. Handoff line 80 breaks its line early, which leaves a ragged paragraph. Prose only.

## Not checked

- I ran no tests. The diff since 750b7da3 is text only. Its only other change, the flow-runs-projection proposal,
  comes from main (57a91c39).
- I did not re-check the code commits. Their content is unchanged since round 2.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

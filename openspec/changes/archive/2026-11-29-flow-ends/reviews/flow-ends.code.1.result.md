Verdict: pass

Reviewer: claude-opus-5-5 (same family as the builder; owner: no GPT reviewers since 2026-11-28).

## Blocking findings

None. All five tasks are ticked and their work is in the diff. `fail` (crates/cicada-actors/src/flow.rs:2526) only takes `Latch::Failed` and a returned error with no latch. It checks `failures + 1` against the message's own policy with `retries_after`, as the core's `failure_decision` does, and ends at once when there is no policy. Refusals (`Latch::Permanent`, `InProgress`, unreplayed entries, `check_output`), `apply` errors, killed turns and panics never reach it. A main failure calls `cancel`; cleanup success with `failure` set ends `failed`. The reason is cleaned and cut. The owner's docs equal 74e42cad. The version is 0.27.0 everywhere.

## Notes

1. flow.rs:2540 and 2314: when the main reason is already 1000 characters long, `"{main}; cleanup: …"` is cut back to the main reason. The `cleanup:` part is lost, so an operator cannot see that the cleanup failed. This follows the spec's wording. Consider keeping room for the cleanup part.
2. flow.rs:512: a done state without `output` decodes only when `null` decodes as `O`. A done run stored before 0.27.0, for a flow that now returns a real output (as onboarding now returns `String`), no longer decodes after a maintenance-window upgrade. The upgrade note (docs/how-to/upgrading.md:284) should say so. This is a handoff caveat for the docs session.
3. flow-events spec, "Failure after publication", second WHEN: the event test (crates/cicada-actors/tests/event.rs:508) no longer shows that a refused or panicked run is recovered by Continue. Generic flow tests cover it.
4. Spec "Stalled continuation": the killed-turn case has no test where every attempt is killed. Only panic, refusal, cancel and purge have one. By construction the behaviour is unchanged.

## Not checked

I did not run the test suite, clippy, fmt, the gate or E2E. I relied on the builder's report. I did not run `openspec validate`. I skimmed the rewritten contract and fixture JSON and did not diff them field by field.

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28

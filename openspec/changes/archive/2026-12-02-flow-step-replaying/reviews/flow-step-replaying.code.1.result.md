Verdict: pass

## Blocking findings

None.

## Checked

- Tasks 1-4 are ticked and their work is in the diff: `Step::replaying` (flow.rs:1243), the rustdoc with a doctest and both rules, the unit test, the integration test with `Op::Mark`, the changelog, the handoff, and the commit with the finishing checks.
- Spec: "Once per point" and "A retried turn" are covered by `a_mark_under_not_replaying_is_noted_once_per_point_and_again_by_a_retried_turn`. "After a suspension" (a new step, and a sleep not over as the last entry) is covered by `replaying_holds_ahead_of_saved_entries_and_after_a_suspension_in_the_same_execution`.
- Behaviour: every suspension path sets `latch` (`run`, `sleep`, `send`, `request`, a wait's New/Close/Waiting/Parked, `refuse`). `replay` moves the cursor only on a match. `decode` and the cleanup lookups clear their in-progress latch only on success, so `replaying()` is false only at a point nothing has suspended, with nothing saved ahead. A retryable step error goes through `fail`, which returns `Err` without a commit, so the "at least once" text in the rustdoc and changelog is true.
- AGENTS.md rules: the version is 0.29.4 in Cargo.toml, Cargo.lock, both SKILL.md, plugin.json and openapi.json. CHANGELOG has an Added line. The doc comment is there, and no schema or wire change.
- Docs: the only protected file in the diff is the generated `docs/openapi.json` (version line). `docs-handoff.md` matches the code, names where the text goes and its caveats, lists Blocking: none, and says no prose is written yet.

## Notes

1. The spec requirement's list of suspensions leaves out "a wait's decision", which design decision 1 and the rustdoc include. This is wording only.
2. No test reads `replaying()` over a `Cleanup`. It works through `Deref`, which is fine, but nothing pins it.
3. The `Flow` trait rustdoc now names an exception (a log line). The handoff asks the guide to say the same, so the two will match.

## Not checked

I ran no tests. I relied on the builder's report (actors 824, examples doc/docs/skill, clippy, fmt, openspec validate). I did not check PostgreSQL or the workspace build, and did not check the merge of the shared 0.29.4 version files with log-filter-caps-bollard.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

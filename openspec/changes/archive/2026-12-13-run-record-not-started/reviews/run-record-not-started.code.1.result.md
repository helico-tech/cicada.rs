Verdict: pass

Reviewer: claude-opus-5-5, same family as the builder (owner: no GPT, 2026-11-28).

## Blocking findings

None.

Tasks 1-5 are ticked and in the diff. `forget` is the last step of the three paths that end before the container (`run.rs` 963-993) and of `on_cancel` (`start` none, `setup` saved, after the give-backs). `outputs` is set inside `decide` and on `outputsUnavailable`. `AGENTS_VERSION` is 4, the three snapshots are recorded again, and the version is 0.38.0 in `Cargo.toml`, both skills, `plugin.json` and `openapi.json`. CHANGELOG has the BREAKING note. The handoff is true to the code. The only protected file in the diff is the generated `docs/openapi.json`. Every spec scenario has a test. The rolling-upgrade scenario rests on the version assertion plus the core's registration tests (ADR 0100).

## Notes

1. CHANGELOG, third Fixed entry: the `outputsUnavailable` key "holds the record". It only may hold it, as the code comment says ("may have landed").
2. Handoff section 4: "removes its record first, its last step" reads as a contradiction. Better: "and removes its record as its last step".
3. `a_missing_secret_ends_the_run_before_its_pools` and `a_cancel_before_the_agent_stops_and_removes_the_door` assert that the record is gone and that `forget` ran. They do not assert that the record existed before, or that `forget` saved `{"removed": true}`. Only the plain-spec tests show the check's write.
4. A Cancel that lands between the turn that saves the main `forget` and the turn that returns runs the cleanup's `forget` again. This is harmless (a remove on an empty key is Ok). But if the main remove had failed, the key is then only logged, never named. That is the same as any cancel, but the rustdoc does not say it.

## Not checked

I ran no tests, gate, clippy, fmt, PostgreSQL or E2E; the builder's report is the only evidence for those. I did not check how `ObjectOutputStore::remove` matches keys beyond reasoning: run keys are 32-hex UUIDs and the door key has a `door-` infix, so no prefix collision.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

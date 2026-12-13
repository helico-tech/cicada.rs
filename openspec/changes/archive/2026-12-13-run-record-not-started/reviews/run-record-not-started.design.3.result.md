Verdict: not yet

## Blocking

1. **Contradiction inside the design.** `design.md`, first paragraph: "Version: the unreleased one; nothing breaks." Decision 4, Breakage and the proposal say BREAKING, `AGENTS_VERSION` 4, and a minor version (0.38.0, not 0.37.1). A builder writing the CHANGELOG could follow either. Drop the sentence, or write "BREAKING: the unreleased version becomes a minor one (decision 4)". A one-line fix; nothing else blocks.

## Notes

1. **Stale names after c93ad637.** The proposal's Order says "Before `sandbox-door-command`", and the design's round 2 line says note 5 went to `sandbox-door-command`. Both are now `door-outputs-end`. The proposal also has no out-of-scope statement, which the config's proposal rule asks for: the door's outputs (`door-outputs-end`) and the two accepted leaks.
2. **The `container` path is described wrongly.** On that path the container actor exists. When `output_retention` is set, its removal schedules `remove` of the same key (`crates/cicada-containers/src/actor/mod.rs`, `removed`). So the intro's "nor the containers' `output_retention` … ever finds the record" is false there. A container that was created but refused at start may also have log lines or a cursor from the archiver under the key. So "only the record, as no container wrote there" is not exact. And `forget` can run before the actor's `Remove` lands, so the archiver may write again after it. This is harmless; fix the wording and the rustdoc.
3. **Docs.** The handoff does not name the `cicada-agents` row of `docs/architecture.md` ("`AGENTS_VERSION`, 2 since 0.36.3", and its cancel sentence).
4. **Tests.** The requirement names "its main code failing for good", but no scenario or test covers it. No test replays a journal that 0.37.0 left in flight (waiting at `permit`, or a cleanup past its give-backs) through to `forget`. ADR 0100 asks for that promise when a version is raised. `create_with` in `tests/run.rs` makes both tests cheap.
5. Tests that assert an exact journal (`tests/run.rs:1216` `["setup", "check", "secret"]`, the cancel tests) change with `forget`. The tasks should name them as behaviour changes.

## Questions for the owner

None.

## Not checked

No build or test was run. Earlier review results were not read. I did not check whether the archiver stores a cursor for a container with an empty log.

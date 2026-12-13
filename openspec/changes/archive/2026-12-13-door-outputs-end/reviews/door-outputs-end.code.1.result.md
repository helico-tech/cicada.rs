Verdict: pass

Reviewed by claude-opus-5-5, same family as the builder (owner: no GPT, 2026-11-28).

## Blocking findings

None. All three tasks are ticked and their work is in the diff. Each of the five spec scenarios has a test (the two new tests, plus assertions added to three existing ones). `named_door` comes from the journalled `door` request, and the struct update sets it last. So every end after the `door` request names the key, `notStarted` (`container`) from `read_end` included, and a replay gives the same key. Every return before the `door` request leaves the field out. The snapshot changes only in `RunEnd`, at type version 5. `RunEnd` is `#[non_exhaustive]`, so no struct literal breaks outside the crate. The changelog entries are under 0.38.0, and no protected docs are edited.

## Notes

1. `docs-handoff.md` item 3 names the section `The run's door`. The bullet "goes away as the agent's outputs do" is in `Running a run`, in the **The door.** paragraph (`docs/guide/agents.md:564-565`). The quoted text is exact, so it can still be found.
2. Handoff, "None for … a Claude Code run without an LLM section (no door)": such a spec is refused with `llm.missing`. The Claude Code run that really has no door is one set up before 0.37.0. Name that one instead.
3. `end.rs`, the rustdoc of `RunEnd::door_outputs` says "the output retention of the containers removes both". That holds only when `output_retention` is set. Also, a run cancelled between its door and its container has its agent key removed by `forget`. Better: "leaves both to the containers' output retention", as the design says.
4. `run.rs:47-51`, the `AGENTS_VERSION` rustdoc: ", and [`RunEnd::door_outputs`]" hangs after the "so that … stops claiming the three types" clause. Better: "which added the run's step `forget` and `RunEnd::door_outputs`, so that …".

## Not checked

I ran no build, tests, clippy, rustdoc or `openspec validate`. I did not run Docker or E2E, as told. I did not check the gate evidence for the head. The new tests and the E2E assertion I only read; they rest on the builder's report (241 passed, E2E class 12 passed).

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

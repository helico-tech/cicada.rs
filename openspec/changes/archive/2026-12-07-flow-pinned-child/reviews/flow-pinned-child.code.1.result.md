Verdict: pass

Reviewer: claude-opus-5-5, same family as the builder (owner: no GPT, 2026-11-28).

## Blocking findings

None.

## Checked

- Tasks 1-4 are ticked, and their work is in the diff. `Target::pinned_to` has rustdoc and a doctest. `prepare` refuses a pin without a create, after the address and self-target checks and before the message is built. The pin goes in the `Outbox`. `apply` creates with `create_raw_with` / `create_child_raw_with` and `CreateOptions::pinned_to`. `JournalEntry` is unchanged.
- Each spec scenario has a test. A pinned child, a pinned independent actor and an unpinned child are in `a_pinned_send_creates_its_target_pinned_and_replay_creates_nothing`, which also covers replay: the pinned actors are deleted, and the replay creates nothing. `request_flow` is in `a_flow_request_pins_the_child_run_it_creates`. A pin without a create, and a pin out of bounds (201 characters or a NUL, on a new and on an existing target), are in `a_pin_without_a_create_or_out_of_bounds_fails_for_good_without_effects`.
- The core's `buffer_create_raw` checks the pin first, before reading the store, so "also when the target exists" holds. The remote lease wire carries `pinnedTo`.
- Version 0.31.0 is set in `Cargo.toml`, `Cargo.lock`, both skills, `plugin.json`, `openapi.json` and `CHANGELOG.md`. The minor bump fits the batch, because the open placement and permits changes are breaking.
- No protected docs are in the diff. The handoff's anchors exist: actors.md lines 1159 and 1189-1190, architecture.md line 648, and the core guide's "Pin an actor to an executor". Its error texts match `limits::check_pin`, and its status says no prose is written yet.

## Notes

1. The `Target` struct doc says creates are "pinned to a node with `Target::pinned_to`". "Optionally pinned" would read better.
2. Design decision 5 has no test. It says replay ignores a pin added later to a saved send. It is not a spec scenario.
3. The "no pin in the entry" check compares key sets with the unpinned entry. That is true by construction, because `JournalEntry` has no pin field.

## Not checked

I ran no tests, fmt, clippy, `openspec validate`, rustdoc link build, gate or E2E. The builder did not run the gate or E2E either.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

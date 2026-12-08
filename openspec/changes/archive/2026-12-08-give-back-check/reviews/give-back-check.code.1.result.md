Verdict: pass

Reviewed by claude-opus-5-5 (same family as the builder; owner: no GPT, 2026-11-28).

## Blocking findings

None.

All five tasks are ticked and their work is in the diff. `pools.rs` now checks for a pool request before it looks for `{id}:release`. A real take behaves as before. A misused id now fails for good, with or without a release. Each scenario of `specs/flows` has a test. The new scenario "Not a take, with or without a release" is covered by `give_back_of_a_main_entry_that_is_no_take_fails_for_good_with_or_without_a_release`. The version is 0.33.0 everywhere the rules ask for it (Cargo.toml and Cargo.lock, both SKILL.md files, plugin.json, openapi.json). The CHANGELOG has a `Fixed` line with the upgrade effect. No protected docs were edited. The docs handoff is true to the code: the text it quotes from `docs/guide/actors.md` (line 567) is there.

## Notes

1. `crates/cicada-actors/src/flow/pools.rs` ~253-254: the rewrapped rustdoc of `give_back` leaves a short line ("turn for good. The cleanup ids it saves") before "are stored in saved journals…". Join the two lines.
2. `crates/cicada-actors/tests/flow_request.rs`, the doc comment of `Oversee`: the same kind of uneven break at "with a deadline of `timeout` seconds / when not zero".
3. The design says nothing generated changes, but `crates/cicada-containers/tests/contracts/test.container.json` changed: its `Check` description was rewrapped. This is correct. `tests/actor.rs` compares that fixture as text, descriptions included. The hash did not change. Consumer snapshots compare by hash (`cicada_test::check_contracts`), so they are not affected.

## What I did not check

- I ran no tests, fmt, clippy or openspec validate. The builder's report and the brief cover those.
- I did not run the new permits test against the old `pools.rs` to confirm that it fails there. From reading the code, the case with the release would end `Cancelled` and fail the `Cancelling` assertion.
- I did not check how the 0.33.0 section merges with `actor-last-turn`.
- There is no gate evidence for head yet. Under ADR 0083 the batch gate records it.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

Verdict: pass

## Blocking findings

None.

## Checks

- Head 9035b358 is on base b980d6a0 (merge-base equals main).
- `git diff main feat/door-without-llm-tools -- CHANGELOG.md` holds 9 added lines and no removed ones, all inside
  `## 0.40.0 — unreleased`, at the end of `### Changed`: this change's three entries (`command` run's door gets no
  tools, no `tool.invalid` for a `command` spec, the `door` help and `a_door_without_the_llm_is_ready`).
- Main's 0.40.0 section (65 lines) is kept whole in the head's (74 lines); `diff` shows no line lost. No entry
  appears twice.
- `git diff 39f44215 9035b358 -- CHANGELOG.md` holds only main's own additions (run-usage-whole-run's paragraph,
  its `### Changed` entry, and door-price-tiers' extra test name), so the three entries are as round 2 passed them.
- None of the added lines is over 120 columns.

## Notes

1. Line 8 of the 0.40.0 section ("give each model its highest tier, ... at a fifth of what it") is 123 columns. It
   already is on main (b980d6a0), so it is not this change's; the docs session or the next change touching the
   section can rewrap it.

## Not checked

The diff outside `CHANGELOG.md` (round 2 passed it; the requester checked the patch-id). No tests run.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

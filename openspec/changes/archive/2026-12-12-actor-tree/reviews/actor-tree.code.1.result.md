Verdict: pass

Reviewer: claude-opus-5-5 (same family as the builder; owner: no GPT, 2026-11-28).

## Blocking findings

None.

Checked: all four tasks are ticked and in the diff. Each of the six `specs/cli` scenarios has a test in `tests/cli.rs`.
The walk is right. `max - entries - found` cannot underflow. The store reads `limit + 1`, so `next` is set only when
more rows exist. `ORDER BY address` (SQLite binary, PostgreSQL `COLLATE "C"`) matches `sorted`'s byte order.
`Cli::check` uses the command that `try_get_matches_from_mut` built, so the error names the host's binary.
CHANGELOG has Added and Fixed entries. Every version is 0.36.1. The only protected file in the diff is the generated
`cli.md`. `Get` is private, so the new variant breaks nothing. The handoff is true to the code.

## Notes

1. `tree.rs`, doc of `children`: "(two with `skip` still unseen)" is wrong. With nothing left, the limit is 1 either
   way. The behaviour is correct; fix the comment.
2. `lines`, `node` and the serializer recurse once per level. A very deep chain with a large `--max` could overflow the
   stack. This is unlikely: `--root` already treats more than 64 levels as a bug.
3. "… stopped at 1 actors" reads oddly. This is cosmetic.
4. The departure (a page of 1 per pending actor once `--max` is used up) is sound. The stop line is exact, at no more
   cost than a full walk of the actors read.
5. Only `get actors` tests the label-check usage line. `create actor` takes the same path.

## Not checked

I ran no tests, clippy, fmt or gate, and no PostgreSQL or E2E. I did not regenerate `cli.md` to compare it. I did not
check the TUI build.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

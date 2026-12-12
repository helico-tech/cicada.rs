---
id: projection-api.code.2
kind: code
change: projection-api
round: 2
base: e14c5bb8e7965570802db34fb08ed9931eb0b84c
head: 8801df4d3da6ed90052467086c0f81f2e5820709
built-by: claude-opus-5-5
previous: d49a4356cae4aa60dd4882a9543ac9e6a9ea67b6
requested: 2026-12-12T20:03:29+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done projection-api.code.2 <file>`.

## Note from the requester

Version: 0.36.3

Round 2 (builder claude-opus-5-5), head 8801df4d3da6ed90052467086c0f81f2e5820709, rebased on main without conflict.
Round 1 passed; this round checks round 1's four notes, taken in code.

1 the ROW cell goes through the KEY column's `escaped` helper (DEL and C1 escaped; JSON's own escapes stay), test
a_projected_row_escapes_del_and_the_c1_controls_in_its_key_and_row in crates/cicada-app/src/output.rs; the wide actor
listing's STATE column (self.state.to_string()) is left as it was. 2 get_rows_says_on_stderr_that_a_version_is_still_being_built
in crates/cicada-app/tests/cli.rs runs the real binary (`get rows broken --all`), stderr exactly the line, stdout only
the header; the failing actor is created before the node starts. 3 the handoff's Status lists the checks as run. 4 a
`projection_name` value parser calling a new public `cicada::projection::check_name` (wraps the store's name rule);
malformed names are usage errors (Balances, .., a/b, 9lives, empty); help unchanged, cli.md not rewritten; check_name in
the changelog and the handoff.

Checks: fmt; clippy --workspace --all-targets; cicada-app 278 (all features 310); cicada-axum and cicada-client 317;
cicada-examples --test docs 11; cicada --features testing --test projections 4. Not re-run: the whole workspace.

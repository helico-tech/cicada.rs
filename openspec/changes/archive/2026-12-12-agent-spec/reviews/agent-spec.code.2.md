---
id: agent-spec.code.2
kind: code
change: agent-spec
round: 2
base: 61743e87b2209cebdda03f282b02a3e1dc023663
head: e03b15a6f1f705fd6556dbcf9ef8beb7236f6299
built-by: claude-opus-5-5
previous: be3331ed5bb87a428ee1fdd1746392b0963da6a7
requested: 2026-12-12T11:28:23+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done agent-spec.code.2 <file>`.

## Note from the requester

Version: 0.36.0

Round 2 after a rebase conflict at landing (round 1 passed). Builder claude-opus-5-5, head
e03b15a6f1f705fd6556dbcf9ef8beb7236f6299 on feat/agent-spec, rebased on main 61743e87 (sandbox-runner landed and
opened 0.36.0).

Please check only the resolution: CHANGELOG.md keeps one `0.36.0 — unreleased` section; sandbox-runner's summary and
BREAKING paragraph unchanged, then a short cicada-agents paragraph ("It breaks nothing."); sandbox-runner's Changed
unchanged; under Added sandbox-runner's entries first, then the three cicada-agents entries; dependency-trees.sh keeps
both crates' checks; Cargo.lock moves only cicada-agents to 0.36.0; no other change against round 1's head be3331ed.
(Known: sandbox-runner's "No other Cicada crate changes" reads oddly now; the loop rewrites the summary at the release
commit.)

Checks on the new head: fmt; cargo test -p cicada-agents --all-features 21; workspace clippy -D warnings; --test docs
11; --test skill 18; dependency-trees.sh.

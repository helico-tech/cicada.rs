---
id: sandbox-mcp.code.2
kind: code
change: sandbox-mcp
round: 2
base: e75c8b6feddd65c8431cdf0f072fa21fe040dd42
head: 844d9909e7b3558c3ecd73125265e14a60665447
built-by: claude-opus-5-5
previous: 8e54a5d81b028d3aad74aa641cc927ca080ea28d
requested: 2026-12-12T11:38:47+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-mcp.code.2 <file>`.

## Note from the requester

Version: 0.36.0

Round 2 after a rebase conflict at landing (round 1 passed). Builder claude-opus-5-5, head
844d9909e7b3558c3ecd73125265e14a60665447 on feat/sandbox-mcp, rebased on main e75c8b6f (agent-spec landed and added to
0.36.0).

Please check only the resolution: CHANGELOG.md keeps one `0.36.0 — unreleased` section; the summary keeps the
sandbox-runner paragraph with sandbox-mcp's sentence on the built-in tools, the BREAKING paragraph and main's
cicada-agents paragraph; the `cicada-sandbox mcp` entry under Added after the other cicada-sandbox entries and the
dependency-trees line, before the three cicada-agents entries; no other change against round 1's head 8e54a5d8.
(Known: "No other Cicada crate changes" in the sandbox-runner paragraph; the loop rewrites the summary at the release
commit.)

Checks on the new head: fmt; cargo test -p cicada-sandbox --all-features 95; workspace clippy -D warnings; --test
docs 11; openspec validate --strict.

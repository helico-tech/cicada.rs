---
id: agent-spec.code.1
kind: code
change: agent-spec
round: 1
base: 9676e685d4f7d10b2e8ef6d622473e006a92627d
head: be3331ed5bb87a428ee1fdd1746392b0963da6a7
built-by: claude-opus-5-5
requested: 2026-12-12T11:23:07+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done agent-spec.code.1 <file>`.

## Note from the requester

Version: 0.36.0

Builder: claude-opus-5-5. Head be3331ed5bb87a428ee1fdd1746392b0963da6a7 on feat/agent-spec, two commits on main 9676e685
(main has since landed sandbox-runner, which also opened 0.36.0; merged at landing).

Report:
- Tasks 1-4 in 76a5f960: crate crates/cicada-agents with RunSpec and its check, the policy types, Catalog.
- Task 5: opened `## 0.36.0 — unreleased`, raised every version place to 0.36.0, Added entries, the crate in
  scripts/ci/dependency-trees.sh, docs-handoff.md.
Checks: cargo test -p cicada-agents --all-features 21 (9 spec, 9 catalog, 3 doc); crate clippy -D warnings; workspace
clippy clean; fmt; --test docs 11; --test skill 18; dependency-trees.sh; cargo deny check advisories; openspec validate
--strict; openapi test 16. Not run: cargo test --workspace, gate.
Small choices not in the design: rules inside one item in a fixed order (per input name then reserved, then
instructions, then per skill name then path); a mount named twice is mounted once; item names in messages cut after
100 characters; policy and config types #[non_exhaustive] with `new` constructors; group maxima checked against the
floors too.
Breaking: none. Docs: handed off, no blockers (guide section, AGENTS.md row, README and skills/cicada/SKILL.md crate
lists, the resolver's PACKAGES with that route).

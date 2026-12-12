---
id: sandbox-door-catalog.code.1
kind: code
change: sandbox-door-catalog
round: 1
base: 142c1e2bbac49d135d9721dc7fed972ad760770b
head: a0f60ac3ef3361c3a55c1ae7fc0d9d7beaa8352e
built-by: claude-opus-5-5
requested: 2026-12-12T22:04:05+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-door-catalog.code.1 <file>`.

## Note from the requester

Version: 0.37.0 (BREAKING, with sandbox-network)

Builder claude-opus-5-5, head a0f60ac3ef3361c3a55c1ae7fc0d9d7beaa8352e on main 142c1e2b (main has since moved only in
openspec/changes/). Three commits.

Tasks: all 6. 1 `decimal`, `upstream_base`, `PRICE_PLACES` and `BUDGET_PLACES` public and outside the `door` feature;
`url` a workspace dependency; cicada-agents still builds without the `door` feature. 2-5 as designed. 6 changelog
entries under 0.37.0 with a summary sentence and a Breaking sentence; the docs handoff.

Checks (PostgreSQL up): fmt; clippy --workspace --all-targets; clippy -p cicada-sandbox -p cicada-agents --all-targets
--all-features; cargo test --workspace 5,057 passed; feature-builds.sh and dependency-trees.sh; openspec validate
--strict. Not run: E2E (no task asks for it), the gate.

Departures: the snapshot tool refuses a contract change at the same version 4, so the builder deleted
tests/contracts/test.agent-container.json and recorded it again at version 4 (v4 never released; AGENTS_VERSION stays
3; the flow's contract did not change). `Checked::Resolved` now boxes `Resolved` (clippy's large enum variant; the JSON
is the same). Open: the documented catalog's prices are worked out from the recorded costUSD values (opus
$5/$25/$6.25/$10/$0.5, haiku $0.1/$0.5/$0.125/$0.2/$0.01, both 1M context), not checked against the published list or
a long-context tier; the handoff flags it.

Breaking: a claudeCode run without an LLM section is refused; a host's own policy sets Resolved.llm with
ResolvedLlm::new; the container's contract changes. Docs: handed off, no blockers.

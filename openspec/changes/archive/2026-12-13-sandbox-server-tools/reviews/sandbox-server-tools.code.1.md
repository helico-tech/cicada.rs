---
id: sandbox-server-tools.code.1
kind: code
change: sandbox-server-tools
round: 1
base: a349d70cd1720a576528b80f2d0e5f1171884173
head: cd8c6b1188c6aa879fb33091bb32ab2da4858909
built-by: claude-opus-5-5
requested: 2026-12-13T01:00:28+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-server-tools.code.1 <file>`.

## Note from the requester

Version: 0.37.0

Builder claude-opus-5-5, head cd8c6b1188c6aa879fb33091bb32ab2da4858909, rebased on main a349d70c.

Tasks: all 5 (the catalog's server tools; the spec and the answer; the rule; the rules' list on Refusal; changelog,
handoff and finishing checks).

Checks: fmt; clippy --workspace --all-targets -D warnings and cicada-agents --all-features; cargo test --workspace
with PostgreSQL 5156 passed; cargo test -p cicada-agents --all-features 164; cargo doc -p cicada-agents --no-deps -D
warnings; feature-builds.sh; openspec validate --strict. Not run: gate, E2E (no task asks for it).

Departures: llm.serverTool is checked after llm.model and before llm.budget. The setter ResolvedLlm::server_tools also
runs check() at its end. The server tools reach door.json through ResolvedLlm::door_file, which DoorContainer::inputs
already calls. In tests/egress.rs one existing test now expects llm.model instead of trifecta, as the new order
requires. The three contract snapshots (version 4, unreleased) deleted and recorded again. The 0.37.0 changelog entry
from sandbox-egress-catalog said trifecta came "before llm.*"; changed to say trifecta is the catalog's last rule.

Breaking: HarnessSpec::ClaudeCode gains server_tools; trifecta is now the catalog's last rule; the new rule
llm.serverTool. Docs: handed off, no blockers; the handoff gives the catalog's full order of rules, replacing the
archived sandbox-egress-catalog handoff's item 2: image.unknown, mount.unknown, egress.unknown, limits.*, llm.model,
llm.serverTool, llm.budget, trifecta.

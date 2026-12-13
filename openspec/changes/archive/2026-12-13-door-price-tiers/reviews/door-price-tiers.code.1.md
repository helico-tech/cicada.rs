---
id: door-price-tiers.code.1
kind: code
change: door-price-tiers
round: 1
base: 61b7f41c97d0a70274264f39594b4d9c43b9c185
head: 50218d809787a4cb45fd1d76062fe97b7cd769b6
built-by: claude-opus-5-5
requested: 2026-12-13T10:10:18+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done door-price-tiers.code.1 <file>`.

## Note from the requester

Version: 0.40.0 (opens it; BREAKING: AGENTS_VERSION 6).

The builder's report (claude-opus-5-5): tasks 1 to 4 done, no departures. `Price::above` (`Step`), prices picked by
each answer's own prompt (input, cache-write and cache-read tokens), a cut answer by the same rule; the door's check
refuses a bad step. `PriceStep`, `ModelPrices::above`, carried to door.json; the rustdoc rule updated; AGENTS_VERSION 6
and the 3 snapshots recorded again. `LlmConfig` example: Opus 5.5 at 4/20/5/8/0.20, Haiku's step, a cut about $10.56
on Opus and $1.32 on Haiku; the E2E `llm_section` the same. Version places at 0.40.0; CHANGELOG `## 0.40.0 —
unreleased` with the upgrade note.
Checks: fmt; clippy workspace and both crates with all features; cicada-agents 254, cicada-sandbox 260 passed;
cargo doc -D warnings; cicada-examples --doc 103, --test docs 11, --test skill 18; openspec --strict; E2E
AgentRunDockerTest 13 passed (171 s). Not run: cargo test --workspace, PostgreSQL.
Breaking: AGENTS_VERSION 6; a `Price` literal needs `above: None`; a catalog with a step needs the 0.40.0 door image.
Docs: handed off, no blockers.

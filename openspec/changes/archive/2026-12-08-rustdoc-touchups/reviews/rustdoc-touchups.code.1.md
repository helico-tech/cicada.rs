---
id: rustdoc-touchups.code.1
kind: code
change: rustdoc-touchups
round: 1
base: b3ed5dacb91daaf8fad286539bb15461f9bd45a5
head: 8fc0410de3463afa929797de2b95941d3ed6cda1
built-by: claude-opus-5-5
requested: 2026-12-08T20:19:08+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done rustdoc-touchups.code.1 <file>`.

## Note from the requester

Version: 0.33.1

Builder report (claude-opus-5-5), head 8fc0410de3463afa929797de2b95941d3ed6cda1, three commits on main b3ed5dac.

1. get_actor's rustdoc names address, state, version, parent, pin and last-turn time, links ActorSnapshot; keeps the
   route and None for an absent instance. ActorSnapshot's rustdoc already covered all fields; unchanged.
2. Cleanup::give_back and Oversee paragraphs rewrapped at 120 columns, same words.
3. Version 0.33.1 in Cargo.toml, Cargo.lock, both SKILL.md, plugin.json, docs/openapi.json (regenerated);
   CHANGELOG "## 0.33.1 — unreleased" with a Changed line; docs-handoff.md: no user prose changes.
4. Finishing checks.

Checks: cargo doc -p cicada --no-deps 0 warnings; fmt check; clippy -p cicada -p cicada-actors --all-targets
--all-features -D warnings clean; cicada doctests 24+3; flow_request 24; cicada-examples --test docs 11, --test skill
18; openspec validate --strict; cargo test -p cicada -p cicada-actors --all-features with PostgreSQL 2935 passed.
Not run: gate, workspace tests, E2E.

Departure: cargo doc warned twice before the change (redundant explicit link targets Delivery::At and
Delivery::After in the rustdoc of Sends, crates/cicada/src/observer.rs); dropped them and rewrapped that paragraph.
Rustdoc only, in a crate the change touches.

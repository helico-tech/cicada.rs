---
id: door-without-llm-tools.code.2
kind: code
change: door-without-llm-tools
round: 2
base: 578529f6f0844ecb976e2bfaba8c1b3b0c5c2347
head: 39f44215a0763845b31885040b414ef50b8a15c5
built-by: claude-opus-5-5
previous: 6fea367c6601868b2bd700f936a653e47994cc11
requested: 2026-12-13T10:26:25+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done door-without-llm-tools.code.2 <file>`.

## Note from the requester

Version: 0.40.0.

Round 1 blocked on B1: the spec delta now also MODIFIES "A run gives its door the app's tools" (copied whole), the app server and the tool.invalid refusal for claudeCode runs only, a command run dropping the section; its scenario names a claudeCode spec. Notes taken: main.rs lines 53 and 105 wrapped (and two 121-column lines in policy.rs), the module doc names CONNECT and /mcp. Checks: openspec --strict, fmt, clippy for both crates with all features, rustdoc -D warnings. Doc comments and spec text only.

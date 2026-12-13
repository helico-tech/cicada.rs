---
id: door-subscription-token.code.2
kind: code
change: door-subscription-token
round: 2
base: f1dc3d63562d6cd9b3aeadd274d10c5abc32e9b4
head: d820fad9dcc98595b615e85c6b5f5c6309d36732
built-by: claude-opus-5-5
previous: 64d10348bf15238127ee5214a4712d5708533087
requested: 2026-12-13T09:17:49+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done door-subscription-token.code.2 <file>`.

## Note from the requester

Version: 0.39.0.

Round 1 passed with four notes, fixed in one commit before landing: the AGENTS_VERSION doc (an older node reads a resolved run with keyKind and drops the kind; the raise keeps such runs off it); a test that a stored ResolvedLlm without keyKind reads as apiKey; ADR 0107 names the oauth beta allowance; two rustdoc lines wrapped and the snapshots recorded fresh (only the ResolvedLlm description line changed, versions stay 6). Checks: fmt, clippy -D warnings, cicada-agents 251, cicada-sandbox 256, rustdoc, cicada-examples --test docs 11, openspec --strict.

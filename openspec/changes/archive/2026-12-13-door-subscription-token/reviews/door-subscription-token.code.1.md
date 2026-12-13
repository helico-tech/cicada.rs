---
id: door-subscription-token.code.1
kind: code
change: door-subscription-token
round: 1
base: f1dc3d63562d6cd9b3aeadd274d10c5abc32e9b4
head: 64d10348bf15238127ee5214a4712d5708533087
built-by: claude-opus-5-5
requested: 2026-12-13T09:12:42+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done door-subscription-token.code.1 <file>`.

## Note from the requester

Version: 0.39.0 (unreleased; BREAKING only through the agent contract snapshots).

The builder's report (claude-opus-5-5): tasks 1, 2 and 4 done; task 3 (the check against the API) skipped, as no
token was given; `recording.md` and the handoff say so. `door::KeyKind`, `door::OAUTH_BETA`, `DoorFile::key_kind`
(written only for `oauthToken`; refused in a file without the LLM part); with `oauthToken` the door sends
`Authorization: Bearer` and no `x-api-key`, adds `oauth-2025-04-20` once, and lets a request name that beta even when
`betas` does not list it (with an API key such a request is still refused unless `betas` lists it).
`cicada_agents::KeyKind` (JsonSchema), mapped in `ResolvedLlm::door_file`; `apiKey` default, not written. Snapshots
put back and recorded again under version 5 (container and door changed). ADR 0107 accepted. Also took run-effort's
review notes (a 127-column rustdoc line; the `AGENTS_VERSION` doc).
Checks: fmt; clippy workspace and both crates with all features, -D warnings; cicada-agents 251, cicada-sandbox 256
passed with all features; cargo doc -D warnings; cicada-examples --test docs 11, --doc 103; openspec --strict.
Not run: E2E (none asked), the real-API run (no token). Docs: handed off, no blockers.

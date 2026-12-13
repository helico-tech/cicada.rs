---
id: door-system-output-config.code.1
kind: code
change: door-system-output-config
round: 1
base: 9afd2b526b7473085ccc32b4ad84e609fdaf14d6
head: ffd05d093b7ff38701710005df1d3c28c2807f42
built-by: claude-opus-5-5
requested: 2026-12-13T08:13:23+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done door-system-output-config.code.1 <file>`.

## Note from the requester

Version: 0.38.1, Release: now. Not breaking.

Built by a Claude builder on main f416fea1; the change loop rebased it cleanly onto main 9afd2b52 (only
`openspec/changes/sandbox-door-command` moved), its own diff unchanged.

Builder's report, in short:
- Task 1: replayed the 122 recorded POST /v1/messages bodies of the first recording through the real door over HTTP
  (scratch test, deleted, never committed; no record text printed or copied), with the recording's 10 betas, server
  tool `web_search`, prices for opus-5-5 and haiku-5-5. Before the fix: 9 passed, 113 refused, all for message key
  `output_config`; no other refusal. After: 122 of 122 pass.
- Task 2: the rule in `check_message` through a new `check_message_output_config` (`door/rules.rs`), with rustdoc.
  Departure: `check_message` reads the role before the key loop, so a message with no role and an extra key is
  refused for the role first; the rule name stays `message`.
- Task 3: `tests/door.rs`: `claude_code_request` has `output_config` on its system message;
  `a_system_messages_effort_or_empty_output_config_passes`, `another_output_config_on_a_message_is_refused_naming_it`.
- Task 4: `## 0.38.1 — unreleased` with a Fixed entry; version 0.38.1 everywhere; handoff (the guide's message-key
  line, an `Upgrade to 0.38.1` note on the door image).
- Checks: fmt; clippy workspace and cicada-sandbox all features -D warnings; cargo test -p cicada-sandbox
  --all-features (tests/door.rs 59 passed); rustdoc -D warnings; openspec validate --strict; cicada-examples --test
  skill 18; E2E AgentRunDockerTest 12 passed. Not run: cargo test --workspace, gate.

Do not run Docker or the E2E suite.

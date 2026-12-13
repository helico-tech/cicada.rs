---
id: door-without-llm-tools.code.1
kind: code
change: door-without-llm-tools
round: 1
base: 578529f6f0844ecb976e2bfaba8c1b3b0c5c2347
head: 6fea367c6601868b2bd700f936a653e47994cc11
built-by: claude-opus-5-5
requested: 2026-12-13T10:23:19+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done door-without-llm-tools.code.1 <file>`.

## Note from the requester

Version: 0.40.0 (unreleased; this change is not breaking in the API).

The builder's report (claude-opus-5-5): tasks 1 to 3 done. `Checked::tools(spec, resolved)` clears `tools` and `app`
for a `command` spec, unchecked, keeping the policy's marks; rustdoc of `AgentRun`, `Checked::tools`,
`Resolved::tools`/`Resolved::app` updated. New test `a_command_runs_door_gets_no_tools`; the two
`a_host_policys_bad_*` tests check that a `command` run passes with no server and no app saved. A comment on the
test's made-up price step (door-price-tiers' review note). The `door` help, `--in` doc and module doc of
cicada-sandbox's main.rs; `a_door_without_the_llm_is_ready` in tests/egress.rs. Three CHANGELOG lines under Changed.
Corrections of the change's own text after the build: the new scenario says 204 (as the live spec's Ready), and
decision 3 says a door without the LLM part serves the CONNECT proxy and /mcp from door.json's mcp.
Checks: fmt; clippy workspace and both crates with all features; cicada-agents and cicada-sandbox with all features,
0 failed; cargo doc -D warnings; openspec --strict. Not run: E2E, PostgreSQL. Behaviour changes of 0.39.0: a host
policy's tools no longer reach a command run's door; a bad tool in a host policy's answer to a command spec no longer
refuses the run. Docs: handed off, no blockers.

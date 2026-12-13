---
id: door-outputs-end.code.1
kind: code
change: door-outputs-end
round: 1
base: 6b229d4ce0086c379e74acfcedd57151090b52ed
head: 0bee53eff8ff4337afec8336333a51731f5a3615
built-by: claude-opus-5-5
requested: 2026-12-13T05:35:25+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done door-outputs-end.code.1 <file>`.

## Note from the requester

Version: 0.38.0 (BREAKING through the contract snapshot, under run-record-not-started's AGENTS_VERSION 4).

Built by a Claude builder on main 6b229d4c, head 0bee53ef.

Builder's report, in short:
- Task 1: `RunEnd::door_outputs` (`doorOutputs`) with its rustdoc, set from the saved `setup` on every end after the
  `door` request (`noEnd` and `notStarted`/`container` included); assertions added to three tests and two new tests
  (`a_run_refused_by_its_pool_names_no_doors_outputs`, `a_run_whose_container_was_not_made_names_its_doors_outputs`);
  the `AGENTS_VERSION` rustdoc names the field.
- Snapshot: the checker refuses a contract change without a version raise, and 0.38.0's raise is unreleased, so the
  builder put the three agent snapshots back as before 24fa0192 (type version 4) and recorded them again at 5 (1 + 4);
  only `test.agent-run.json` differs from main.
- Task 2: `AgentRunDockerTest` reads the door's `usage.json` from `end.door_outputs` and checks it equals the door's
  container name.
- Task 3: `Added` entry under 0.38.0, a summary sentence, a note in the BREAKING paragraph and the `Changed` entry;
  handoff.
- Checks: fmt; clippy workspace -D warnings and cicada-agents all features; cargo test -p cicada-agents
  --all-features 241 passed; rustdoc -D warnings; cicada-examples --test docs 11; openspec validate --strict; E2E
  AgentRunDockerTest 12 passed. Not run: cargo test --workspace, gate.
- Docs: handed off, not blocked.

Do not run Docker or the E2E suite.

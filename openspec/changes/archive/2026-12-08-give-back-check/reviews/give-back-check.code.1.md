---
id: give-back-check.code.1
kind: code
change: give-back-check
round: 1
base: bc92c361083693a59474557241dd02870fdd17ad
head: 29f1cbfbec0c4066809d696452d6ac62478c1d3b
built-by: claude-opus-5-5
requested: 2026-12-08T15:33:54+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done give-back-check.code.1 <file>`.

## Note from the requester

Version: 0.33.0

Builder (claude-opus-5-5) report, head 29f1cbfbec0c4066809d696452d6ac62478c1d3b on main bc92c361:
- Task 1: in flow/pools.rs the pool-request check runs before the look for a main `{id}:release`; rustdoc follows.
  New two-case test in permits.rs fails without the fix (run ends Cancelled instead of staying Cancelling).
- Task 2: flow_request.rs `cancel_flow_of_a_run_found_existing_fails_for_good`,
  `a_repeated_start_child_in_keeps_the_runs_first_input_journal_and_route`; placement.rs
  `release_and_give_back_name_the_holder_of_the_answer`; permits.rs doc comment names the S3 conformance test.
- Task 3: ten long comment lines rewrapped (only outputs/memory.rs 20 stays); FolderOutputStore paragraph;
  placement_duplicate.rs module doc.
- Task 4: CHANGELOG Fixed line; docs-handoff asks only for an upgrade-guide line.
- Departures: rewrapping actor/wire.rs 67 changed the description (not the hash) in
  crates/cicada-containers/tests/contracts/test.container.json, regenerated with CICADA_UPDATE_CONTRACTS=true;
  nothing in docs/reference/contracts changed. It opened the 0.33.0 section (Cargo.toml/lock, both SKILL.md,
  plugin.json, docs/openapi.json version, `## 0.33.0 — unreleased`); actor-last-turn, built in parallel, opens the same
  section and is merged at landing.
- Checks: fmt clean; clippy clean; cicada-actors --all-features 965 passed; cicada-containers --all-features 387;
  cicada-examples --doc 77, --test docs 11, --test skill 18; cargo test --workspace with PostgreSQL 4310 passed;
  openspec validate --strict valid. No E2E (not needed), no gate.

---
id: client-wait-state.code.1
kind: code
change: client-wait-state
round: 1
base: 8bfdb61d8d9d91a272a402926fa54dc61b262386
head: c86b314cb1d1d1e88edfd0be359a51a6eaa07190
built-by: claude-opus-5-5
requested: 2026-12-08T09:14:04+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done client-wait-state.code.1 <file>`.

## Note from the requester

Version: 0.32.0

Builder report (claude-opus-5-5): all four tasks done. Task 1: unavailable_status and unavailable_transport in
crates/cicada-client/src/lib.rs, used by turns.rs, actor_api.rs and the send retry, classification unchanged. Task 2:
wait_state with rustdoc, the ClientError::Invalid doc line, 4 tests in tests/client.rs. Task 3: 0.32.0 in Cargo.toml,
Cargo.lock, both SKILL.md, plugin.json, docs/openapi.json; CHANGELOG `## 0.32.0 — unreleased`; docs-handoff.md.
Checks: fmt; clippy workspace -D warnings and cicada-client all features; cargo test -p cicada-client --all-features
(39 in client.rs); cicada-examples --test docs 11, --doc 67, --test skill 18; openspec validate --strict; cargo test
--workspace with PostgreSQL 4169 passed (--no-fail-fast). One earlier run failed once in cicada-app
node_config_for_sees_the_selected_types_in_host_order_and_flags_win (nodes.len() 0, not 1); passed 3 of 3 alone;
unrelated to this change. No gate, no E2E.
Departures: wait_state checks the real HTTP status for "unavailable", not the status in the body (as turns.rs does).
One extra test from the spec: a base URL that is not http or https gives a builder error and sends no request. The
handoff's guide example waits for any end of a run, not only Done.

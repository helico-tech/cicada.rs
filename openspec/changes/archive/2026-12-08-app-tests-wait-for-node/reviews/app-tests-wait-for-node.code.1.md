---
id: app-tests-wait-for-node.code.1
kind: code
change: app-tests-wait-for-node
round: 1
base: 869c2af12712716c961fd1a92e477a9368728b69
head: cfe8e614ae08ae3f3b357130401139f52669d9a7
built-by: claude-opus-5-5
requested: 2026-12-08T09:52:00+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done app-tests-wait-for-node.code.1 <file>`.

## Note from the requester

Version: none (fast lane, tests only)

Builder report (claude-opus-5-5): all 3 tasks done. A helper listed_nodes(client, count) in
crates/cicada-app/tests/app.rs waits with `eventually` for at least `count` node rows; used by the two tests of the
proposal and by a_worker_handles_what_a_serving_node_that_hosts_nothing_accepts (waits for 2). Nothing outside tests/.
Checks: cargo test -p cicada-app --test app 20 of 20 under load (24 busy processes on 18 cores, load ~22); control
run with the old test file under the same load failed 3 of 20 (app.rs:62 and app.rs:79). fmt; clippy workspace
-D warnings; cargo test -p cicada-app --all-features 280 passed; openspec validate --strict. Not run: PostgreSQL
variants, E2E, gate.

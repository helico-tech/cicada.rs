---
id: sandbox-door.code.1
kind: code
change: sandbox-door
round: 1
base: c4e4c2355aa9b7f2210d05e865929f2f3217b951
head: 7435e4ad11eb7c6f7346c144c112e715fd2df461
built-by: claude-opus-5-5
requested: 2026-12-12T19:56:04+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-door.code.1 <file>`.

## Note from the requester

Version: 0.36.3

Builder claude-opus-5-5, head 7435e4ad11eb7c6f7346c144c112e715fd2df461, two commits on main c4e4c235.

Tasks: all 5. Tasks 1-4 in one commit 8a587a02: crates/cicada-sandbox/src/door/ (mod.rs, rules.rs, server.rs), the
`door` command in main.rs, tests in tests/door.rs. Task 5: CHANGELOG Added entry and docs-handoff.md.

Checks: cargo fmt --all --check; clippy -D warnings on the workspace and on cicada-sandbox --all-features; cargo test -p
cicada-sandbox --all-features (31 door, 41 runner, 72 others); cargo test -p cicada-agents; cargo test --workspace 5,180
passed (PostgreSQL skipped: no store touched); scripts/ci/feature-builds.sh and dependency-trees.sh with their new
cicada-sandbox lines; cicada-examples --test docs 11; openspec validate --strict; docker build --target sandbox (aws-lc-sys
compiles on musl, Dockerfile unchanged, the image's binary has `door`). Not run: the gate and E2E.

Departures: the body is read through http_body_util::Limited at 32 MiB instead of axum's DefaultBodyLimit, to tell 413
from a broken body (400); adds http-body-util as a workspace dependency.
Choices the design left open: every credential header present must carry the token; a wrong method on a served path is
404; a query other than beta=true is 403; source keys allow-listed per source type; keyFile a relative path below /in;
an empty serverTools prefix refused; contextTokens 0 refused. Block-key lists from the builder's reading of the API
reference (sandbox-door-llm checks them against the real API). The door checks the upstream certificate against the
system roots, so the door image needs CA certificates (sandbox-door-llm).

Breaking: none; cicada-sandbox gains the default feature `door`, cicada-agents keeps default-features = false. Docs:
handed off, no blockers (AGENTS.md map row, architecture paragraph, agents guide section, upgrade guide note).

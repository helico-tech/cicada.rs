---
id: sandbox-app-tools.code.1
kind: code
change: sandbox-app-tools
round: 1
base: 9937f4503e4508b6f646e02a88f7be00ce9d5c75
head: cf37de665a0757d20b1a71ee30a2585d66c292d0
built-by: claude-opus-5-5
requested: 2026-12-13T01:32:27+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-app-tools.code.1 <file>`.

## Note from the requester

Version: 0.37.0

Built by a Claude subagent (opus) from `tasks.md`; head 06dd6618 on main 778b4f43, rebased cleanly by the change loop
onto main 9937f450 (only `openspec/changes/` moved; the branch's own diff is unchanged), now cf37de66.

Builder's report, in short:
- Tasks 1-4 done; `cicada-agents` only. New module `src/tools.rs` (provider and route) instead of `route.rs`.
- Checks passed: `cargo fmt --all --check`; clippy cicada-agents --all-targets --all-features -D warnings;
  `cargo test -p cicada-agents --all-features` 186 passed (10 new in `tests/app_tools.rs`); `cargo doc -p
  cicada-agents --no-deps` -D warnings; `scripts/ci/feature-builds.sh`; `openspec validate --strict`. Not run:
  workspace tests, PostgreSQL (no store touched).
- Answers the design does not name, copied from the door's side (`feat/sandbox-door-mcp`, `tools.rs`) so they agree:
  another `MCP-Protocol-Version` 400; "a key that names no run" 404; non-JSON body -32700, a batch -32600; a
  notification 202; error bodies JSON-RPC errors with `id: null`; a call without `arguments` gives the provider `{}`.
- New dependencies: `http-body-util`, `subtle` (both in the workspace), `tracing-subscriber` as a dev-dependency.
- The log line for a missing secret names the secret, never its value.
- Breaking: none; no contract moves. Docs: handed off, no blockers.

From the change loop, for the reviewer: decision 2 says the route does not use the actor system. Check what "a key
that names no run" means in the code (an empty or malformed key, or a lookup of the run), and that it does not read
the store.

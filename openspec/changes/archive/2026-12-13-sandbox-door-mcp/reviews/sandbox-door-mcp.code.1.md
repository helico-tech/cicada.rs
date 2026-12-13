---
id: sandbox-door-mcp.code.1
kind: code
change: sandbox-door-mcp
round: 1
base: 1a695575008b473ce38db911b2e8adf5684216da
head: 12cc13adecb28875db26fe433cda720f616c6933
built-by: claude-opus-5-5
requested: 2026-12-13T01:24:31+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-door-mcp.code.1 <file>`.

## Note from the requester

Version: 0.37.0

Built by a Claude subagent (opus) from `tasks.md`; head 12cc13ad on main 1a695575, not rebased: a rebase onto the
newer main stops on `CHANGELOG.md` alone (sandbox-mcp-catalog landed meanwhile, in `cicada-agents` only), which the
builder resolves at landing. Review base..head as recorded.

Builder's report, in short:
- All 5 tasks; two commits, the code and the changelog with the handoff. The addendum from sandbox-mcp-run's design
  review is in: `McpServer.credential_file` optional (no `Authorization` without it); an unreachable server (name
  does not resolve, connection refused) answered as a tool error counted in that tool's `errors`.
- Checks passed: `cargo fmt --all --check`; clippy cicada-sandbox --all-targets --all-features -D warnings;
  `cargo test -p cicada-sandbox --all-features` 254 passed (86 unit, 4 new in door/mcp.rs; door.rs 49 with 5 new bad
  MCP configs; new tests/mcp.rs 15, run 40 times in a row without a failure); `cargo check -p cicada-sandbox
  --no-default-features`; `scripts/ci/feature-builds.sh`; `openspec validate --strict`; `cargo check -p
  cicada-agents --all-targets`. No PostgreSQL or E2E (no task names them).
- Departure: on a paused clock with real loopback sockets each test makes one call first so the door holds an open
  session, then pauses; so the 30 s list limit is shown with only the hanging server asked while paused, not "all
  servers asked at once" under the paused clock.
- Choices where the design was silent: an MCP-Protocol-Version the door does not speak is 400, not counted; a body
  that is not one JSON-RPC message (a batch) is 400 counted as `body`; a call after the stop is 503 counted as
  `stopping`; a server answering an MCP version the door does not speak fails its session; tool definitions passed
  whole with only `name` replaced; the MCP calls have their own 8 places, apart from the LLM's.
- Breaking: none. Docs: handed off, no blockers (the cicada-sandbox row of docs/architecture.md, the AGENTS.md map
  row; agents-guide facts wait for sandbox-mcp-run).

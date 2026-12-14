---
id: node-client-dot-segments.code.1
kind: code
change: node-client-dot-segments
round: 1
base: d8322486f6fcfcbd7fdebd04b4de7f28180eecd8
head: 26206aec6492de12eb812e5ab3e06469ff3c8025
built-by: gpt-6.3-astra
requested: 2026-12-14T16:21:41+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done node-client-dot-segments.code.1 <file>`.

## Note from the requester

Version: 0.40.2

Both tasks complete. ActorClient::node rejects "." and ".." before sending a request. The regression test records every request and verifies the raw paths for n.2/a and %2E. Updated the changelog and docs handoff. Version files already specified 0.40.2.

All checks passed with zero failures. The focused run passed 4 tests, the integration run passed 45, and the full client run passed 107 with PostgreSQL configured, including 6 doctests. Docker’s ClusterApiTest passed all 11 scenarios. Formatting, strict Clippy and strict OpenSpec validation passed. Workspace checks and the gate remain with the batch per ADR 0083.

From the regression test, with /api as the base path, n.2/a produces /api/nodes/n.2%2Fa and literal %2E produces /api/nodes/%252E.

No design deviations, open questions, new concepts or breaking changes. CLI and TUI node detail lookups share the restriction. Node listings and turn filters are unchanged. Docs handed off, no blockers.

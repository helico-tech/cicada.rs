---
id: app-host-command.code.1
kind: code
change: app-host-command
round: 1
base: 5eaa811e7995abc31c39256dbf5a3afd170ae4ff
head: 0ba0ae3a0ef59141785c55cca80766f69a5d2fcc
built-by: claude-opus-5-5
requested: 2026-12-08T09:38:53+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done app-host-command.code.1 <file>`.

## Note from the requester

Version: 0.32.0

Builder report (claude-opus-5-5), grouped app-host-command + app-node-hooks on feat/app-host-command: all 7 tasks done.
Checks: fmt; clippy cicada-app all features -D warnings and workspace; cargo test -p cicada-app --all-features with
PostgreSQL 280 passed; cargo test --workspace with PostgreSQL 4192 passed; cli_reference with tui passed,
docs/reference/cli.md unchanged; cicada-examples --doc 67, --test docs 11, --test skill 18; E2E SampleExecutorTest 7
passed (a second run alone; the first overlapped another builder's E2E run on the shared compose project);
openspec validate --strict for both.
Beyond the design: serve now reports "opt-out conflicts with tokens" before a bad tokens line, for App::tokens too,
so tokens_with never calls f under --no-auth; both still exit 2 before the store opens (in the handoff). An internal
config::resolve_or takes the default server as a last source. CommandContext lives in config.rs, exported at the
crate root next to HttpContext. From now on a new built-in command or global flag breaks hosts that use its name;
the changelog says so.

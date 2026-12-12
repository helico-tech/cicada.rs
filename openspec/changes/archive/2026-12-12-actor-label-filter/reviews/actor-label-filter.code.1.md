---
id: actor-label-filter.code.1
kind: code
change: actor-label-filter
round: 1
base: 0732493c165a2cad16f4b0a80c94a5a458feedb8
head: c427d1d75e775cc212c5628977f7a2321e08ff71
built-by: claude-opus-5-5
requested: 2026-12-12T08:23:44+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done actor-label-filter.code.1 <file>`.

## Note from the requester

Version: 0.34.0

Builder (claude-opus-5-5) report, head c427d1d75e775cc212c5628977f7a2321e08ff71 on feat/actor-label-filter:

- Tasks 1-6 done. Checks: fmt clean; clippy -D warnings clean; cargo test --workspace with PostgreSQL 4477 passed;
  cicada-examples doc 81, docs 11, skill 18; E2E ClusterApiTest 11; openspec validate strict.
- Flaky: `a_hook_error_stops_the_worker_and_exits_1` (worker_http) failed 4 runs in a row on fresh binaries during
  task 4, then passed on the same commit, on main and in the full workspace run (timing, fresh macOS binary).
- Departures: new public constants `cicada::api::LABEL_FILTER_HEADER` and `LABEL_FILTER_APPLIED`, shared by server
  and client. The "server ignored the filter" error is `ClientError::Body` (a new variant would break: ClientError is
  not non_exhaustive). `--label` repeats and more than 16 are checked after clap in `Cli::check` (usage error, exit 2).
- Docs: handed off, no blockers.

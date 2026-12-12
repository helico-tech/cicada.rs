---
id: sandbox-runner.code.2
kind: code
change: sandbox-runner
round: 2
base: 2b1409fd892af90e66bf6afe9107e4f6102944f8
head: 6d66b466bc9e2df8a867b4dc169dd8c779ac107c
built-by: claude-opus-5-5
previous: 4f5944b2da5fb7c4721b61728dfb5beea2cdbeb8
requested: 2026-12-12T11:18:12+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-runner.code.2 <file>`.

## Note from the requester

Version: 0.36.0

Round 2 after fix round 1. Builder claude-opus-5-5, head 6d66b466bc9e2df8a867b4dc169dd8c779ac107c on feat/sandbox-runner,
one commit on 4f5944b2 (round 1's head).

Fixes:
1. Blocking 1 by option (b), texts only: `run` rustdoc (runner.rs), the handoff caveat and stop bullet, and the
   CHANGELOG Added entry now say the harness returns once stdout and stderr are closed, then the runner as process 1
   kills every other process; a process that left the group (setsid) and holds the output keeps the run open until it
   closes it or the run is stopped, as the program itself could; the kill comes before the session copy and the result
   check.
2. Note 1: the spec's SIGTERM requirement matches design 6 and the code.
3. Note 2: main.rs uses try_parse; a usage error prints the cause on stderr, writes no end.json and exits 6; --help and
   --version exit 0; test `a_usage_error_is_the_runner_own_failure_and_help_is_not`.
4. Note 5: clap optional behind default feature `cli`; the binary and tests/runner.rs have required-features cli; with
   --no-default-features cargo tree shows no clap.
Notes 3 and 4 were not asked (3 went to agent-transcripts' proposal; 4 dropped).

Checks: fmt; workspace clippy -D warnings; cargo test -p cicada-sandbox --all-features 36 unit, 6 + 21 integration,
8 doc; openspec validate --strict; --test docs 11; cargo check -p cicada-sandbox --no-default-features;
dependency-trees.sh; clippy and tests of the crate with --no-default-features (36 + 6 + 8).

# Tasks

Normal lane, `Release: now`. Version: 0.35.0, in its section of `CHANGELOG.md` (not released yet). Follow `design.md`;
the spec is `specs/sandbox-events`.

- [x] 1. **The group and its guard.** Decisions 1 and 2: `process_group(0)`, the guard that kills the group once (after
  the run, on drop, on an error) through `nix` 0.31 on Unix. Verify: tests for "A failed emit", "A background process
  after a normal exit" and "A dropped run", each checking that no process of the group runs a moment later (for
  example by a pid file and `kill(pid, 0)` through `nix`). The existing `a_failed_emit_kills_the_program` and
  `dropping_the_run_kills_the_program` leave nothing behind.
- [x] 2. **The prompt, then stdin.** Decision 3. Verify: a test for "A program that reads stdin after its output".
- [x] 3. **Changelog and finishing checks** (ADR 0083: no gate). The `cicada-sandbox` entry of 0.35.0 says that a
  harness kills its program's group. `cargo fmt --all --check`; `cargo clippy --workspace --all-targets`;
  `cargo test -p cicada-sandbox` three times, then check that no `sleep` or `sh` it started still runs;
  `cargo deny check advisories`; `bash scripts/ci/dependency-trees.sh`; `openspec validate sandbox-process-group
  --strict`. Commit.

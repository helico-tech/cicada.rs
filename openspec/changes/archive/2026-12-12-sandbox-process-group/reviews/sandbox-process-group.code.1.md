---
id: sandbox-process-group.code.1
kind: code
change: sandbox-process-group
round: 1
base: af6cd472d87c192e95fbf0561cd62e651c60a40d
head: 4a97c4c4735e9237b74f2f30df5538a110953fbc
built-by: claude-opus-5-5
requested: 2026-12-12T10:45:27+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-process-group.code.1 <file>`.

## Note from the requester

Version: 0.35.0

Builder: claude-opus-5-5. Head 4a97c4c4735e9237b74f2f30df5538a110953fbc on feat/sandbox-process-group, two commits on
main af6cd472. Release: now (blocks 0.35.0: the gate found a `sleep` left behind by a cicada-sandbox test).

Report:
- Task 1: `run_program` spawns with `process_group(0)` on Unix; a `Group` guard SIGKILLs the group once via
  `nix::sys::signal::killpg` and disarms; it fires after the run, on an error, and on drop; a gone group is ignored;
  `kill_on_drop` stays. `nix` 0.31.4 (feature `signal`, no defaults), Unix-only dependency. Tests in
  `crates/cicada-sandbox/src/command.rs` with pid files, waiting up to 5 s for `kill(pid, 0)` = ESRCH; the existing
  failed-emit and dropped-run tests extended; a new test for a background process after a normal exit.
- Task 2: when the output ends before the prompt is written, the harness finishes the write (closing stdin) before the
  wait. Tested with a 1.4 MB prompt and `exec >/dev/null 2>&1; cat > prompt.txt`.
- Task 3: a line in the cicada-sandbox entry of 0.35.0; docs-handoff.md.
Checks: without the fix the 4 new/extended tests fail; cargo test -p cicada-sandbox --all-features 3 runs: 25 unit,
6 integration, 6 doc; fmt; clippy workspace and crate all-features -D warnings; cargo deny check advisories;
dependency-trees.sh; openspec validate --strict; cicada-examples --test docs 11. Nothing left running. Not run: gate,
full workspace. Departures: none. Breaking: none. Docs: handed off, no blockers.

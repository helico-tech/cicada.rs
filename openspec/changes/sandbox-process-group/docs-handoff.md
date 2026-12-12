# Docs handoff for sandbox-process-group

Version: 0.35.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

None that needs prose. On Unix a harness of `cicada-sandbox` now runs its program in a process group of its own and
kills the whole group when the run ends, fails or is dropped, so a process the program started, in the background too,
does not outlive the run; a process that starts a session of its own leaves the group and is not reached. The harness
also finishes writing the prompt and closes stdin before it waits for the program. No public item changes; the
`Harness` trait's rustdoc says it (written here), and the `cicada-sandbox` entry of 0.35.0 in `CHANGELOG.md` too. `nix`
0.31 is a new Unix-only dependency of the crate. Proven by the tests of `crates/cicada-sandbox/src/command.rs`:
`a_failed_emit_kills_the_program`, `a_background_process_is_killed_after_a_normal_exit`,
`dropping_the_run_kills_the_program` and `a_program_that_reads_stdin_after_its_output_gets_the_whole_prompt`. No
guarantee row changes. No guide has a user for the crate yet (`agent-run` gives it one).

## 1. The kill of the group, when the sandbox guide is written

**Where.** The sandbox section that `sandbox-events`' handoff (item 3) plans, when `agent-run` gives the crate a user.
**Text.** A harness kills its program's whole process group when the run ends, fails or is dropped.
**Caveats.** A process that starts a session of its own (`setsid`) leaves the group; only the runner's kill of every
process in the container catches it. Not on Windows: there only the program is killed.

## Blocking

None.

## Status

Ran `cargo test -p cicada-sandbox --all-features` three times (25 + 6 + 6 doctests passed each time, 0 failed), then
checked that no `sleep` or `sh` it started still ran; `cargo fmt --all --check`; `cargo clippy --workspace
--all-targets -- -D warnings` and `cargo clippy -p cicada-sandbox --all-targets --all-features -- -D warnings`;
`cargo deny check advisories`; `bash scripts/ci/dependency-trees.sh`; `cargo test -p cicada-examples --test docs`;
`openspec validate sandbox-process-group --strict`. All passed. Item 1 is proposed text for a later guide; no prose is
written.

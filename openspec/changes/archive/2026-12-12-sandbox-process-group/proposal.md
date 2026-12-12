# Proposal

## Why

The batch gate of 0.35.0 (2026-12-12, second run) failed: `cargo test --workspace left processes behind`. The test
`a_failed_emit_kills_the_program` of `cicada-sandbox` runs `sh -c "echo first; sleep 30; touch survived"`; the harness
kills `sh` and leaves its `sleep` running. The code review of `sandbox-events` named this (note 2): a harness kills only
its program, not what the program started, so Claude Code's tool processes outlive a dropped run or a failed emit. A process that starts a session of its own leaves the group; only
`sandbox-runner`'s kill of every process catches it.
0.35.0 cannot be released until it is fixed.

## What Changes

- A harness runs its program in a process group of its own, and kills the whole group when the run ends: after the
  program's exit, when the run's future is dropped, or when an emit fails.
- The harness finishes writing the prompt and closes stdin before it waits for the program (note 3).

## Lane

Release: now

## Out of scope

- The runner's kill of every process left after the program and its stop (`sandbox-runner`, decisions 5 and 6).

## Order

After `sandbox-events`. Before `worker-store-test-timing`.

## Impact

Crates: cicada-sandbox.

No API changes; a harness's kill reaches further. The changelog of 0.35.0 says so.

# A20 — Two E2E runs at once do not break each other

Source: the gate on `84c3bbbb`, 2026-12-24.

## Problem

Every E2E run uses the same names on the machine: the compose project `cicada-rs-e2e` (`e2e/src/docker.rs:137`), the
ports 9081 to 9095, the single containers, the label and the prefix of the agent runs. A run removes all of them when it
starts (`teardown(false)` in `run_suite`, `e2e/src/lib.rs`) and again when it ends. So a second run takes the first
one's containers away.

It happened: a builder ran one class (`CICADA_E2E_ONLY=AgentRunDockerTest`) from 14:16 to 14:24:38 UTC. The gate's suite
started at 14:22:53. The builder's teardown at 14:24:38 removed the gate's cluster under
`no_lost_or_duplicated_outcomes_while_a_node_is_killed_and_restarted`, and the gate was red with three failures:
"container is marked for removal and cannot be started". Builders and reviewers run one class to check their work while
the gate runs; that is wanted.

## Change

A run takes a lock for the whole machine before its first teardown and holds it until its last one is done. A second run
waits, and says so in one line: what it waits for, and which process holds the lock. The lock goes with its process,
however that ends, so a killed run leaves none behind (an advisory file lock, not a file that must be deleted).

- The lock's file is at one path for every worktree and every `TMPDIR`: the gate sets its own `TMPDIR`.
- The wait must not run into the gate's own time limit unnoticed. Look at what `scripts/gate.py` allows for the E2E
  check, and bound the wait with a clear error.
- An interrupted run (`ctrl_c`) tears down before it lets go of the lock.

Names per run instead of a lock would let two suites run at once, on a Docker of 4 CPUs and 8 GB. That is not wanted.

## Done when

- [x] A test without Docker: a second taker waits until the first one is dropped, and a holder that is killed blocks
      nobody.
- [x] By hand, in the report: two runs of one class, started a second apart from two worktrees, both pass.
- [x] `e2e/README.md` says that a run waits for another one.

## Check

```sh
cargo test -p cicada-e2e
CICADA_E2E=1 CICADA_E2E_ONLY=SqliteNodeTest cargo test -p cicada-e2e -- --nocapture
```

## Out of scope

Running two suites at the same time. The PostgreSQL that the unit tests share.

# Design

`DockerRuntime::start_with_files` (`crates/cicada-containers/src/docker/mod.rs`, `start_found`) attaches to the
container's stdin, starts it, writes the files and an end line, half-closes stdin, then reads the attach's output to
its end, on the belief that "Docker ends the attach once it has copied stdin". Docker answers the attach's upgrade
first and only later, for a `StdinOnce` container, waits for the container to stop before it ends the attach
(`daemon/attach.go`: `defer <-ctr.State.Wait(ctx, WaitConditionNotRunning)`). When the start has already made the
container running by then, the attach, and so the start turn, lasts as long as the container. Version: the
unreleased one.

## Decisions

1. **Return after the half-close.** After `write_all` and `shutdown()`, drop the attach and return `Ok`; the comment
   says why. Docker still copies the bytes it got into the container's stdin and closes it (`StdinOnce`). A stdin-only
   attach sends nothing back, so dropping the read side loses nothing and makes no reset. Measured in the diagnosis:
   0 of 60 starts hung, each with the whole file and a closed stdin; two full runs of `AgentRunDockerTest` passed,
   door starts 105 to 457 ms. Not taken: reading with a time bound, which adds the bound to every start that loses the
   race; a create without `StdinOnce` and `exec "$@" </dev/null` in the wrapper, which changes the create body and the
   wrapper's detection, with care for containers older versions made.

2. **Files that did not arrive** stay the wrapper's to report: it exits 1 before the command runs ("the secret files
   did not arrive"), as the spec's scenario "The stream breaks" says, and the actor ends the container `failed` as
   today. A write that fails before the half-close is an error of `start_with_files`, as today.

## Tests

E2E, `ContainerDockerTest`: a step starts twenty containers whose command is `sleep 300`, each with one secret file
and each `start_with_files` under a 10-second bound, and checks that each start returns, each container runs, and each
has its file; then removes them. At the rate measured it fails before the fix with about 99% certainty. The existing
secret-file steps miss it as their containers exit at once, which ends the attach; `FakeRuntime` has no attach.
`AgentRunDockerTest` passes in full again.

## Breakage

None. Handoff: a line in the upgrade guide for hosts on 0.28.1 to 0.36.3 whose containers with secret files run for
long: a start could hang until the container exited; the changelog's `Fixed` entry says so.

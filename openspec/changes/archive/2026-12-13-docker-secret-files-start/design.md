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

2. **Files that did not arrive** stay the wrapper's to report: it exits 1 before the command runs, with
   `cicada: the secret files did not arrive` in its logs, as the spec's scenario "The stream breaks" says, and the
   actor ends the container `exited` with code 1, as today (round 1, B1). A write that fails before the half-close is
   an error of `start_with_files`, as today. `start` without files on a container made with `secret_files` takes the
   same path with no files, and returns after the half-close too.

## Tests

E2E, `ContainerDockerTest`: a step makes twenty containers whose command reads stdin to its end, prints a marker and
its secret file, then runs `sleep 300`; it starts nineteen with `start_with_files` and one with `start` and no files,
each under a 10-second bound, and checks that each start returns, each container runs, and each prints the marker
and its file (`logs_hold`), which shows the file was written and stdin closed (round 1, notes 1 and 4); then removes
them. At the hang rates measured on OrbStack, 13 to 30% of starts, it fails before the fix with 94% certainty or
more; on native Linux it may pass before the fix (note 3). The existing
secret-file steps miss it as their containers exit at once, which ends the attach; `FakeRuntime` has no attach.
`AgentRunDockerTest` passes in full again.

## Breakage

None. Handoff: a line in the upgrade guide for hosts on 0.28.1 to 0.36.3 whose containers with secret files run for
long: a start could hang until the container exited; the changelog's `Fixed` entry says so.

## Design review

Round 1 (`docker-secret-files-start.design.1`, not yet): the diagnosis holds against `daemon/attach.go`. B1 a
container whose files did not arrive ends `exited` with code 1, not `failed`. Notes taken: the E2E reads the file from
the container's logs after stdin ends, one start without files, the certainty stated by the rates, 10 seconds in the
scenario. Q1: `Release: now` releasing the whole unreleased 0.37.0 is intended, decided in the loop: every release
since 0.28.1 has the hang.

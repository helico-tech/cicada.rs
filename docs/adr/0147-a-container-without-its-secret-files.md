# 0147. A container without its secret files is made again

Date: 2026-12-27

## Status

Accepted (2026-12-27, task N02). Builds on [ADR 0056](0056-shared-external-resource-crates.md) and
[ADR 0057](0057-a-reconciled-container-actor.md). No guarantee and no contract changes.

## Context

A container with secret files starts as a script that reads the files from its stdin, and the node writes them right
after the start. A node that was killed in between left a container that exited 1 and never ran its command. The next
node saw an ended container and took that exit for the end of the job.

For the door of an agent run this cost the run. The door was gone, the agent waited 5 minutes for it, and the run ended
`failed` (`door`), although nothing was wrong but a restart.

Two rules pull against each other. A container job runs its command at most once, and a command can print anything and
exit with any code. So the message of the script and its exit code prove nothing. And Docker starts a container that has
ended again when asked, so a node that is late can start one that another node started before.

## Decision

- **Only proof makes a container again.** The script gets a random text as its name (`$0`), new for each create. When
  its stdin ends before the files are there, it prints that text, says that the files did not arrive, and exits 1.
  `DockerRuntime` reports the start as lost only when all of this holds:
  - the container exited 1, and its whole log is exactly those two lines, on stderr;
  - both were written since the last start, as Docker keeps the log of earlier starts;
  - Docker's events do not know of a second start. An error, or no whole answer within 10 seconds, is a doubt.
- **The command cannot know the text.** The script runs the command through a second `/bin/sh`, whose command line does
  not have it. A shell such as bash runs a script without `#!` in its own process, where the script could read the text
  from `/proc/1/cmdline`.
- **A doubt leaves the end as it is.** An init process keeps the command line with the text, so a container with one has
  no proof. Neither has one whose log Docker cannot read back, nor one that an older version made. A container with
  secret files and without `init` tells Docker so, as the daemon can add one by default.
- **A start that comes too late runs no command.** After its start, and before it writes the files, `DockerRuntime`
  looks whether the container had ended before. Then it kills the container.
- **The runtime says it**, as `ContainerStatus::Failed` with the reason `SECRET_FILES_LOST`, and its `create` replaces
  such a container, whatever the new spec says. Docker removes it by its id, so a node that is late never removes the
  container of another. A runtime that never gives the reason works as before.
- **The container actor goes back to its create step**, with a backoff. The spec, the inputs and the deadline are new,
  and the store is emptied.
- **At most 5 starts**, and then the job ends `failed` (`notStarted`). The number is a label of the container,
  `cicada.container.start`, from the second start on. So polls that see the container running and errors of the daemon
  do not change it, every node reads the same number, and the state of the actor needs no field.

## Not chosen

- **Match the message and the code.** A command can print the same, and would run twice.
- **Mark the start in the store before the files are written.** It says what the node meant to do, not what the
  container got.
- **Write a file from the container when the command starts.** A read-only root has no place for it, and the program can
  delete it.
- **Count in the actor's state.** `errors` counts other failures too and goes back to 0 at each poll that sees the
  container running. A field of its own changes the contract of every container job.
- **Stop the agent when its door ends.** An agent that needs its door no more, or that has just ended, would lose its
  result, and a door whose agent was deleted could not record its end. A door that ends for another reason leaves the
  agent waiting its 5 minutes, as before.

## Consequences

- A node that dies while a container gets its files costs a start and a lease, not the job.
- A container that was started a second time and killed for it exited with 137. When the first end was not saved yet,
  the job ends with that code, although its command may have ended otherwise.
- One case is left in which a command could run twice. A late start must come after a command that said nothing, its
  node must die in the moment between that start and the kill, and Docker must have forgotten the first start: it keeps
  its last 256 events, and none over a restart of the daemon.
- A log archiver can read the container that got no files while the image of the next one is pulled, after the store was
  emptied. The log of the job then starts with the two `cicada:` lines. The store is not emptied after the pull, as a
  late node could then empty what a finished run kept.
- When Docker removed a container and then fails to create the one in its place, or someone else removes it, the number
  starts again at 1. The image is there by then, so little can fail between the two.
- While both versions run, a node of 0.42 that finds a container that a node of 0.43 created and did not start ends the
  job `notStarted`, as it does not know the new script. Its command does not run.

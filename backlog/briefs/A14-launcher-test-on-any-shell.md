# A14 — The launcher's test holds whatever shell `sh` is

Source: the first gate run on the owner's machine, 2026-12-24. `cargo test --workspace` fails on one test, every
time, so the gate stops there and never reaches its later checks. It is built before the other crate tasks.

## Problem

`launcher::tests::a_worker_the_shell_does_not_exec_has_ended_only_when_its_group_is_empty`
(`crates/cicada-conformance/src/launcher.rs:181`) fails at `:188` with `the shell is gone`.

The test needs a shell that stays the parent of the worker: it starts

```text
cd . && sh -c 'trap "" TERM; sleep 30'
```

through `sh -c` (`CommandLauncher::start`, `launcher.rs:100`), sends SIGTERM, and expects the outer shell to end
while its child, which ignores SIGTERM, goes on. It counts on `cd . &&` to keep the shell from replacing itself
with the last command.

That holds for the `sh` of macOS, bash 3.2. Bash from 5.1 on runs the last command of such a list in place of
itself. On this machine `sh` on the `PATH` is bash 5.3 from nix (`/run/current-system/sw/bin/sh`):

```text
/bin/sh (3.2.57):                       the started process is "/bin/sh -c cd . && sleep 3"; children: 1
/run/current-system/sw/bin/sh (5.3.20): the started process is "sleep 3"; children: 0
```

So with bash 5.3 the process that gets SIGTERM is the one that ignores it, and the test's first claim fails. The
launcher is right; the test's command is not. A Linux machine whose `sh` is a recent bash fails the same way.

## Change

The test's command keeps its shell as a parent on every shell: for example the worker in the background and `wait`
after it, so that the shell has something left to do. Check the other tests of the file for the same assumption.

Do not change what `CommandLauncher` runs or how it decides that a worker has ended.

## Done when

- [x] The test passes with `sh` as bash 5.3 and as the `sh` of macOS. Run it both ways, for example with
      `PATH=/bin:/usr/bin:$PATH` in front for the second, and name both results in your report.
- [x] The test still proves its claim: with `CommandLauncher::ended` changed to look at the shell alone, it fails.
      Say that you tried it, then undo it.
- [x] `cargo test -p cicada-conformance` passes.

## Check

```sh
cargo test -p cicada-conformance
PATH=/bin:/usr/bin:$PATH cargo test -p cicada-conformance --lib launcher
```

## Out of scope

Which shell the launcher uses. `docs/how-to/test-a-worker.md` tells a worker's command to `exec`; that stays.

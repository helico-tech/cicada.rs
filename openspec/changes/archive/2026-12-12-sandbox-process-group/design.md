# Design

A harness's program and everything it starts form one process group, which the harness kills as a whole. Found by the
0.35.0 gate, which stops any process a test leaves behind; it blocks that release (`Release: now`). Version: 0.35.0,
in its section; nothing breaks.

## Decisions

1. **A group per program.** `run_program` spawns the program with `process_group(0)` (tokio's `Command` on Unix), so
   its process group id is its process id, and the program's children join it unless they start a session of their
   own (those only `sandbox-runner`'s kill of every process catches).

2. **Kill the group once.** A guard owns the group id from the spawn on. When the run ends (after the program exited
   and its output ended), when the run's future is dropped, or when an error (a failed emit, a read error) ends it, the
   guard sends SIGKILL to the group once and disarms, so a later kill cannot hit a reused id; a group that is gone
   already is not an error. A background process that still holds the program's stdout or stderr keeps the run open
   until it closes them, as today, as the harness reads both outputs to their end (review B1). `kill_on_drop` stays for
   the program itself. Signals go through `nix` 0.31 (`killpg`, feature `signal`; 0.31 is in `Cargo.lock` already), a
   Unix-only dependency of `cicada-sandbox`, as the workspace forbids `unsafe` code; elsewhere only the program is
   killed. The group stays inside `run_program`: `sandbox-runner` reaches every process by its own `kill(-1)` as
   process 1, and in tests drops the run. Not taken: the `kill` program (not in every image); watching the program's
   exit to kill a process that holds the output (more than the release needs).

3. **The prompt is written, then stdin closes.** When the output has ended while the prompt is still being written,
   the harness finishes the write (a broken pipe is fine), then drops the writer, which closes stdin, and only then
   waits for the program (review B3). A program that closes its output and then reads all of stdin gets the whole
   prompt and cannot hang the harness.

## Breakage

- Nothing breaks. A process the program started in the background no longer outlives the run; the changelog's
  `cicada-sandbox` entry says so. `nix` is a new dependency (`cargo deny check advisories`).
- Handoff: none beyond a line for the crate's rustdoc, written here.

## Design review

Round 1 (`sandbox-process-group.design.1`, not yet): B1 the background scenario redirects its output, and decision 2
says a holder of the output keeps the run open; B2 the proposal names the normal exit; B3 decision 3 finishes the
write before stdin closes, with a scenario. Notes taken: `nix` 0.31, Unix only, kill once, the runner's `kill(-1)`,
a detached session leaves the group.

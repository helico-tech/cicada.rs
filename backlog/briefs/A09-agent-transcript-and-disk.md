# A09 — An agent run's transcript is read within bounds; the guide names the disk

Source: audit 2026-12-24, findings 5 and 15. Confirmed by reading; the sizes are estimates.

## 1. Opening a finished run's transcript loads a file the agent wrote

`ended()` in `crates/cicada-agents/src/transcript.rs:420-455` reads `/out/transcript.jsonl` whole
(`read_file`, which is `fs::read` in `crates/cicada-containers/src/outputs/folder.rs:186-200`) and parses every line
into a full `AgentEvent`. The agent writes that file. One line of 90 MiB of nested JSON costs the node over a
gigabyte for one viewer. Other files from `/out` have a size cap; this one has none. A run that was talked into it
by its input, and one click on its transcript, can end the node's process with every actor on it.

**Change.**

- Parse only the two fields the code uses to order and filter the lines (`seq` and the kind) into a small struct;
  do not build an `AgentEvent` per line here.
- Cap the size of the file that is read. Above the cap, take the branch that reads the stored log instead, the one a
  run without `/out/transcript.jsonl` takes today, and say in the transcript's answer that the file was too large.

## 2. An agent run can fill the node's disk

A run has limits on time, CPU, memory and the size of its output
(`crates/cicada-agents/src/container.rs:150-153`), but the container's own file system is writable without a limit.
Docker can limit it only on some storage drivers, so there is no setting that works everywhere.

**Change.** Docs only: `docs/guide/agents.md` and `docs/operations.md` say that an agent run can write until the
disk of Docker's data is full, that a node for agent runs should keep that data on a volume of its own, and how to
watch it.

## Done when

- [x] A test: a transcript file with one line far larger than the cap is answered from the stored log, within
      bounded memory, and the answer says why.
- [x] A test: a file with a deeply nested line under the cap is read without building the nested value.
- [x] The existing tests of `crates/cicada-agents/tests/transcript.rs` pass unchanged.
- [x] Both guides carry the paragraph on the disk.

## Check

```sh
cargo test -p cicada-agents --all-features --test transcript
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs
```

## Out of scope

A disk limit as a setting.

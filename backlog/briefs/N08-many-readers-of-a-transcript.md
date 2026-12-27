# N08 — Many readers of a transcript and a log

Source: the review of N04; A09 recorded the limits before.

## Problem

- Each reader of an ended run holds the whole transcript file, up to 32 MiB, until it leaves: 100 readers took 3 GB.
- `FolderOutputStore::read_logs` reads a log from its start for each page, under one lock per container. With 90000 events,
  20 readers need 28 seconds to catch up and 100 readers 160 seconds.

## Change

- A transcript file is read in parts, as a download of a file is.
- A read of a stored log goes on from where the last one ended, without parsing what came before it.

## Done when

- [x] 100 readers of a transcript of 31 MiB that stop reading take less than 100 MB together.
- [x] 100 readers of 90000 events catch up in a few seconds, and are at most 5 seconds late afterwards.
- [x] The checks of an output store of a user's own (`check_output_store`) hold without a change of that store.
- [x] The tests of the transcript and of the container logs pass unchanged.

## Check

```sh
cargo test -p cicada-containers --all-features
cargo test -p cicada-agents
```

## Out of scope

A limit on the number of readers.

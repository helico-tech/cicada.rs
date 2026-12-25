# 0110. A stored container log is capped

Date: 2026-12-24

## Status

Accepted for backlog task A07. Amends [ADR 0066](0066-container-outputs-at-the-end.md) (what a `Remove` does
while the actor collects) and [ADR 0095](0095-an-object-store-layout-for-container-outputs.md) (two fields of a page).

## Context

With an output store, the container actor stores the whole rest of a container's log before it reports the end. Nothing
capped it, a `Remove` waited for it, and `FolderOutputStore` read and parsed the whole stored log on every
append. So one container that printed millions of lines held up its own end for hours and could take the node's memory.

## Decision

- A writer stores at most `stored_log_lines` (100,000) lines and `stored_log_bytes` (64 MiB) bytes of text of one
  container's log, whichever comes first. Both are fields of `ContainerSettings` and of `ArchiveSettings`, with the same
  defaults. The first lines are kept; the end's own `logs` hold the last.
- `LogPage` gets `cut`, which the writer sets on the page that reaches the cap, and `append_logs` stores it with the
  page. `LogEnd` gets `bytes` and `cut`, so every writer, also after a restart, knows where it stands. A log is cut
  only when the container had more lines. The cursor of a cut page is the one after its last line, so nothing is lost
  between it and a reader that goes on from the runtime.
- The same two bounds hold for what the container actor reads from the container's end on, counted as the runtime gives
  it. A store may drop lines, as the one of an agent run drops `delta` events, so what it holds bounds nothing. Past
  either bound the stored log is marked as cut and the actor goes on to the files and the end. The state counts it
  across the turns (`logLinesRead`, `logBytesRead`). What the `LogArchiver` read before the end does not count, so a
  long agent run whose log was archived live loses nothing.
- An archiver may still store the same log during the collection. A page that it was first to store counts as read. Past
  the bound the actor reads nothing more, only the page that showed there was more. It then tries three times to mark
  the log as cut. When the archiver moves the log on each time, the actor leaves the rest and the mark to it and goes on:
  the end says `logCut`, though the archiver may still store the rest while the container exists. An archiver with
  `page_lines` below the actor's 500 moves the log on by less than the actor counts, so the end can say `logCut` for a log
  below the cap too.
- The end says it in `outputs.logCut`, whatever ended the collection. The actor saves that it reached the cap
  (`logCut` in its state). An end that goes out before that, such as when Docker does not answer, or the name was taken,
  asks the store, for at most 2 seconds. An end that asks no store has only what the actor saved: from the last attempt
  of a poll, from an actor without a store, or after the prefix changed.
- `outputs.logCut` and the three fields of the state are new in Cicada's part of every container job's contract:
  `CONTAINER_VERSION` goes from 0 to 1.
- A cut log counts as collected, so the container is removed at its end, and the lines past the cap are gone, but for
  the tail in the end's `logs`. It stays when that tail could not be read, or the outputs could not be collected.
- A `Remove` sent while the actor collects ends the collection: the next poll sends the end with the error `a Remove
  ended the collection`, and the container is removed. One sent before the container ended still collects first.
- A `Stop` sent while the actor collects does not end the collection. The container has stopped already, and the cap
  bounds what is left. One sent just before the container ended collects too, and the sender cannot tell which it was.
- `log_end` must cost the same whatever the length of the log. `FolderOutputStore` writes the counts into each record
  (`stored`) and reads only the last record; `ObjectOutputStore` reads only the last page already, and writes `bytes`
  into it. Both layouts stay readable by, and read, the versions before: absent, `stored` is counted once from the
  whole log, and `bytes` counts as 0, so only the cap in lines holds for the older part of such a log.

Not chosen: a file with the counts beside the log (two files to keep in step after a crash); a last line in the log
that says it is cut (a container can print the same line); keeping the last lines instead of the first (the store only
appends); counting what is stored in the actor's state (the archiver writes the same log); a setting of its own for
what the actor reads (one more number to keep in step).

## Consequences

- The log holds up the end of a container for at most the turns that the cap takes, 11 by default, also beside an
  archiver with its default pages, and besides tries after errors. An archiver with smaller pages can add a few pages at
  the end of the log, at most 500 divided by its `page_lines`. No container can raise that.
- An agent run without an archiver that printed more than the cap, `delta` events included, has a cut stored log; its
  `/out/transcript.jsonl` is not affected.
- An owner type whose messages take a `ContainerEnded` changes its contract and raises its own version once.
- An output store of a host's own stores `cut` and counts `bytes`; `check_output_store` checks both.
- A user who wants the whole of a long log raises the cap or writes the log to a file in the outputs folder.

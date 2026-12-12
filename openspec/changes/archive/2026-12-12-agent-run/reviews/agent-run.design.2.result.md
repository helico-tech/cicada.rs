Verdict: not yet

Round 1's B1, B2, B3 and B5 are fixed; B4's deadline adds a new problem.

Blocking

1. The end deadline is too short and untested (design 3 `end`, 7; spec). The container's deadline starts after its create turn, which decision 4 gives 35 minutes for a pull (retried up to 7 times); collecting `/out` comes after the end. "Time limit plus 15 minutes" so answers `noEnd` for a healthy run with a slow pull, and gives the pools back while the container may still run, against "for the container's life". The cleanup's wait on `start` has no deadline: a cancel on a dead pinned node holds the pools for ever. Do: a deadline only when pinned, above time, pull, grace and collection (say time + 2 × MAX_TURN + 15 min); the same on the cleanup's wait; scenarios for `noEnd` and a cancel whose container never ends.
2. The proposal's `Decided` still says "the child keyed by the run's key"; design 3 uses a random id.

Notes

- 7: wait only when `main_reply(start)` is `Open`; after a timed-out `end` a cleanup wait on `start` fails for good and the run stays cancelling. `Remove` and the give-backs run whenever `start` was sent.
- 5: `reason` mixes tokens (`noEnd`, `outputs`) with free text; the snapshot fixes it. A closed `reason` plus a `message`?
- 4: "or keeps them first" cannot be done here: the copy keeps the tar's order and `max_files`/`max_read` stop it. Say what a skipped `end.json` answers.
- 6: check `end.json` against the exit code: a runner failing (exit 6) after the agent wrote a `completed` one answers `completed`.
- 3 `read`: one store blip fails a finished run; retry first.

Questions: none.

Not checked: build, tests, Docker's real copy order.

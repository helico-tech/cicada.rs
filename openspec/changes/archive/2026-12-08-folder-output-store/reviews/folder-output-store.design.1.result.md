Verdict: not yet

## Blocking

1. **No rule for who writes a root when an app has several nodes** (design.md Decisions 4 and 5; spec). The `OutputStore` rustdoc promises the append guard "also on other nodes", and the spec promises two archivers store each line once. This store keeps that only inside one process. But the container actor runs on whichever node claims it, `serve` and an HTTP `worker` are separate processes, and Decision 5 runs `expire` from `App::task` (every process) or a `Scheduler` (any node). On a shared mount, writers race: lines are lost or doubled. On local folders, outputs split across nodes. Fix: state the supported setup, for example "every writer, `expire` included, in one process (one node, or the job types and archiver pinned there)". Name the exception in the rustdoc, spec and handoff, and drop `Scheduler`. Consider locks shared across the process, so that two `new(root)` values are safe.

## Notes

1. Simpler: `expire(older_than)` with no stored setting. Or drop `expire`, since the actor's `output_retention` already covers retention.
2. A running container whose log is quiet for `days` loses its stored lines. Put this in the handoff.
3. The lock map never shrinks.
4. The layout now stores the serde forms of `LogLine` and `LogCursor`, so it is a lasting format. Call it stable in the rustdoc.
5. The handoff misses the AGENTS.md map row. "Optionally a skill route" is not decided.

## Questions

- Q1: Keep `expire` next to `output_retention`? My pick: only to clean up outputs whose actor is gone; say so in the Why.
- Q2: Does the layout need an ADR? My pick: no.

## Not checked

Nothing built or run. Checked: the hash vectors (shasum), `openspec validate --strict`, and that the layout matches Factory's code (read only). Not checked: Windows, crash behaviour, real Factory folders.

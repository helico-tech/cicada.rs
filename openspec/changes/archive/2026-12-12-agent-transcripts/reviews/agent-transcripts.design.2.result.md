Verdict: not yet

## Blocking

1. **Unpinned containers are never live** (D3). Only `with_placement` pins; by default `pinned_to` is `None`: every viewer polls, never sub-second. Take "this node" as pinned here or not pinned (`support::eligible`'s rule).
2. **Live path before and after the container runs** (D3). A running run may have no container actor yet, no Docker container (`Conflict`, during a pull) or a `Created` one, whose follow ends at once: the stream ends before the agent writes. A follow can also end while the container runs; `follow_logs` asks for `inspect` after each end. Say: running, follow on; missing or created while the run runs, wait and look again; ended, end. Also: `Unsupported` stops the follow (poll the store); other errors back off, counted; how store errors reach the stream. Add scenarios.
3. **Ended run without `/out/transcript.jsonl`** (D3). The copy skips whole files past its limits, collection can give up, `noEnd` and `notStarted` copy nothing, `output_retention` deletes. Read the stored log then; both gone, an empty stream. Add a scenario.

## Notes

1. Define "ended": `Done`, `Cancelled`, `Failed`; `Cancelling` still runs the container. Spec "`log_end` first, then lines up to its count": the other order leaves a gap.
2. D1: the label holds `ContainerSettings.prefix`, not `R::CONTAINER_TYPE`.
3. D2's "no path stores a delta": the end's log tail (`RunEnd.logTail`) can. Narrow it to the output store.
4. Poll at the host's `ArchiveSettings.interval`, not a fixed 2 s.
5. A killed runner can leave a partial last line in `transcript.jsonl`: skip lines that do not parse.

Round 1: B1 solved (an all-delta page stores its cursor alone); B2 solved (overlap cut by `seq`); B4 solved by ADR 0103.

## Questions

None.

## Not checked

Tests; Docker's follow across a daemon restart; worker ids as `pinned_to`.

Verdict: not yet

## Blocking

1. **`delta` gets stored** (D2). `AgentRuns::containers()` has `with_store`; the actor's end `drain` appends the log's rest unfiltered: a run's last ~2 s, or all without an archiver. Filter in an `OutputStore` wrapper in `cicada-agents`, used by the actor and `archiver()`. That drops `ArchiveSettings.keep`, whose `dyn Fn` breaks its `PartialEq, Eq` derives.
2. **Hole at the store-to-hub handover** (D3, D4). A broadcast receiver gets only later lines; the store lags an archiver round (2 s, 60 s in backoff). Lines between are lost, also after `Lagged`. Options: (a) take `log_end`, give stored lines, then `follow_logs` from its cursor: gapless, no hub or follower task, a Docker stream per viewer; (b) subscribe first, read the store until it reaches the hub's first `seq`. Pick (a).
3. **No scenario for**: an unknown run; a run without a container; how "ended" is read; a follow error while running (from start or `next`?); a reader that looks before the follower starts.
4. **ADR 0097 part 8 departure unnamed**: no `TranscriptStore`, no resume from the last `seq`, other nodes 2–4 s, not ~1 s.

## Notes

1. D5's "current second's count" breaks cursors when stamps go back (stdout and stderr stamped separately): 10, 11, 10 gives skip 1, not 3. Growth is one entry per second: drop it. Move D5 to a fast lane; with B1 this is `cicada-agents` only.
2. `agent-run` note 4 is not taken: `read_logs` lists nothing.
3. Impact still names an HTTP route.
4. State that late viewers get `cut: true` lines.

Fine: the key (as `/out`); the 15 KiB cap, so no Docker split; stderr kept; archiver restarts; store complete at the end.

## Questions

- Q1 (B2): (a) or (b)? Pick (a).

## Not checked

No tests; Docker's stamp order live; object-store poll cost.

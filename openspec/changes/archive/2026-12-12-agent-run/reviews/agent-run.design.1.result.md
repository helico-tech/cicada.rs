Verdict: not yet

Blocking

1. Agent output can stall a run (design 5, 6). A flow cannot save a value with a NUL or over 61 levels (flow.rs): such a `result.json` strands the run, holding container, permit and place. Answer it `invalidOutput` (depth at most 32), clean `end.json`'s strings, journal only bounded values; add a scenario.
2. Container keyed by the run's key (3). Run keys return after `keep` or a delete (ADR 0101), with their output-store folder: a new run without `end.json` answers with the old run's files. A key outside `[A-Za-z0-9_.-]` fails every run. Key it by a journaled random id.
3. Pools from settings break replay (3). Code may branch only on input and journal; adding pools strands running runs. Journal pools and needs early; add an upgrade scenario.
4. Answers outside `RunEnd`. `Unavailable` and an unreadable store end `FlowFailed`; a cancel ends `FlowCancelled`. Specify these, a pool refusal and a result over 64 KiB, with scenarios. The spec holds pools "for the container's life"; 7 gives them back before the stop ends: wait on the main `start` request first.
5. `RunEnd` fields (5). `summary` has no source: no message on `completed` (runner.rs). `RunEnd` needs `JsonSchema`; `cicada_sandbox::Usage` has none, and `Crates:` names only cicada-agents. Own `Usage`; drop `summary`.

Notes

- Call `RunSpec::check` too; a host's policy need not.
- Later spec changes alter both hashes without a Cicada base version: hosts raise `R::VERSION` each time.
- Which `CopyLimits` is `outputBytes`? The node holds it in memory; a big `/out` can drop `end.json`.
- The end wait has no deadline: a dead pinned node holds run and permit.
- Hand off AGENTS.md's cicada-containers row.

Questions

- Q1: Should a cancel answer `RunEnd` `stopped`, not `FlowCancelled`?

Not checked: build, tests, Docker's copy order, agent-spec's final code.

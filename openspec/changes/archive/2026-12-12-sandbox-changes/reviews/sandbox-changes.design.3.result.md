Verdict: not yet

**Blocking**

B1. The agent's `changes.json` can reach `RunEnd` (design 6): the node reads it whenever it is there. After a stop, a timeout or an `endMismatch` it is the agent's: a stopped run reports `written` with any `base`. Pick: put the record in `end.json` (`RunnerEnd.changes`), written last; the node takes it only from an exited container passing the mismatch check with `completed`, `invalidOutput` or `programFailed`. Add the stopped-run scenario.

B2. Decision 3 misses the spec's "could have replaced the git": the owner of a read-only git can `chmod` it, an agent-owned ancestor can be renamed, and the clone runs `sh -c git-upload-pack` (traced). Pick (a): kill and reap every process again after the step, so step code can do nothing the program could not; the root and writable checks go. Or (b): check owner and mode of every ancestor, and use `git init` with alternates.

B3. The proposal's "Decided" says over "the run's output limit", the design a quarter of it. Decision 5's "path order" contradicts `copy_out` and the agents guide (Docker's archive order).

**Notes**

1. Size is at the limit; past 5 tasks, move `sandbox-mcp` items 2-3 out.
2. The id scan must take only a top-level `id`: the MCP SDK writes `id` after `params`.
3. The step's 60 s come out of the run's `time`; a fresh index hashes every file.
4. The walk refuses `.git` in ignored folders (composer, pip source deps), which git never reads (tried).
5. Handoff: the `AGENTS_VERSION` upgrade note, the guide's `outputBytes` line. Say whether the step runs when not process 1. Copy and `RunEnd` requirements belong in `agent-run`.

**Question**

R3-Q1. Does dropping ADR 0097 part 10's bundle need an ADR, as 0104 did? My pick: yes.

**Not checked**: builds, tests; git beyond Apple Git 2.54; Docker's order.

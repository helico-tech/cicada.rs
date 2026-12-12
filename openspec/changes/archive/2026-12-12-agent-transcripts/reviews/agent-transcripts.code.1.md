---
id: agent-transcripts.code.1
kind: code
change: agent-transcripts
round: 1
base: 2f7dbd61a019357e4ecba50ac6c5568a3fa2e8e1
head: ab8e379703f5ea696c6a03c843a9d3e44a3cdb09
built-by: claude-opus-5-5
requested: 2026-12-12T18:24:39+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done agent-transcripts.code.1 <file>`.

## Note from the requester

Version: 0.36.3

Builder's report (claude-opus-5-5), head ab8e379703f5ea696c6a03c843a9d3e44a3cdb09:

Tasks: 1 EventsOnly wrapper drops `delta` stdout lines from appended pages, keeps the cursor; `containers()` and new
`AgentRuns::archiver(&mut self, ArchiveSettings)` use it, archiver keeps the interval for the reader. 2 the reader
`AgentRuns::transcript(&ActorSystem, run_key, from_seq) -> Result<Option<Transcript>, TranscriptError>`,
`TranscriptLine`, `MAX_FOLLOWS`, in `crates/cicada-agents/src/transcript.rs`. 3 the follow on the run's node, cap 32,
errors retried 1 s doubling to 30 s, the 6th in a row ends the stream. 4 E2E step, CHANGELOG 0.36.3 unreleased,
docs-handoff.md, e2e/README.md line, version places 0.36.3.

Checks: fmt clean; clippy -D warnings clean; cargo test --workspace 4104 passed (one handoff link failure fixed, then
--test docs 11/11); --test skill 18; cicada-agents --all-features pass (15 in tests/transcript.rs); E2E
AgentRunDockerTest 5 steps pass on final head; openspec validate --strict. Not run: PostgreSQL tests (no store change).

Builder's readings: "ended" = run flow status Done/Cancelled/Failed; stderr dropped from every source, the follow
included; a live follow passes `delta` events through (ADR 0097: for live viewers); a follow that gives no line waits
one interval before following again; the error counter resets only on a successful output-store read or a followed
line.

Breaking: none. Behaviour: agent containers' stored logs no longer hold `delta` lines. Docs: handed off, no blockers.

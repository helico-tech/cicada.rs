# Docs handoff for agent-transcripts

Version: 0.36.3. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A host reads an agent run's transcript (ADR 0103). New public items in `cicada-agents`:

- `AgentRuns::transcript(&self, system: &ActorSystem, run: &str, from_seq: u64)
  -> Result<Option<Transcript>, TranscriptError>`: `None` for an absent run; else a stream (`Transcript`) of
  `Result<TranscriptLine, TranscriptError>`. `TranscriptLine { seq, line }` holds the event's `seq` and its JSON line
  as the agent container wrote it.
- `AgentRuns::archiver(&mut self, settings: ArchiveSettings) -> Result<LogArchiver, InvalidArchive>`: the
  `LogArchiver` of the runs' containers into the output store; it keeps `settings.interval` for the readers.
- `MAX_FOLLOWS` (32), `TranscriptError` (`Outputs`, `Runtime`, `Follow`, `Actors`, `Run`).
- Changed behaviour: `runs.containers()` and the archiver store the containers' logs without the stdout lines that
  are `delta` events. Stderr lines and every other line are kept as they came.

Proved by `crates/cicada-agents/tests/transcript.rs` (one test per scenario of `specs/agent-run`) and the E2E step
`a_runs_transcript_is_read_while_it_runs_and_after` of `AgentRunDockerTest`.

## 1. The archiver in the set-up

**Where.** `docs/guide/agents.md`, `Running a run`, after the block that builds `AgentRuns`.
**Text.** A host that has more than one node, or that wants the transcript of a running run stored as it goes, runs
the archiver of the agent containers as an app task, as for its own container jobs
(`containers.md`, the `LogArchiver` part). It must call `archiver` before it hands `runs` out, as the call takes
`&mut self`:

```rust
let mut runs = AgentRuns::<FactoryRuns>::new(policy, runtime, ContainerSettings::new("agent-")?, outputs);
let archiver = runs.archiver(ArchiveSettings::new())?;
// app.task("agent-logs", move |stop| archiver.run(stop)), or tokio::spawn(archiver.run(stop))
```

The block is new prose; it follows the test helper `Node::archive` in `crates/cicada-agents/tests/transcript.rs`.
**Caveats.** Without an archiver the container actor still stores the whole log at the container's end, so a late
viewer loses nothing; only viewers on other nodes, or past the follow cap, see nothing until the end. Run one archiver
per Docker daemon, as for any job.

## 2. Reading a transcript

**Where.** `docs/guide/agents.md`, a new section `Reading a transcript`, after `How a run ends` or `Pools and cancel`.
**Text.** `runs.transcript(&system, key, from_seq)` gives the run's events from `from_seq` on, each `seq` once and in
order, the line exactly as the agent container wrote it (so a newer image's fields survive). Where they come from:

- **After the end** (run `done`, `cancelled` or `failed`): `/out/transcript.jsonl` from the output store, every
  stored event whole; when that file is missing (the copy skipped it, the run ended `noEnd` or `notStarted`, the
  outputs were removed by `output_retention`), the stored log; then the stream ends.
- **On the run's node** (its container pinned to this node, or not pinned at all, as without placement): the stored
  lines up to the store's cursor, then a follow of the container from that cursor. An event comes well under a second
  after the agent writes it; `delta` events come too.
- **On another node**: the stored lines, then the store again every interval (the archiver's, 2 s by default). An
  event comes within about two intervals: the archiver's, then the reader's.
- **Before the container exists** (check, permit, place) the reader looks again every interval; a run that ended
  without a container (refused, not started) gives an empty stream.

A viewer that reconnects passes the last `seq` it got plus one.

Example, from `a_viewer_on_the_runs_node_follows_the_container` in `crates/cicada-agents/tests/transcript.rs`:

```rust
let Some(mut transcript) = runs.transcript(&system, "r1", 1).await? else { return Ok(()) }; // absent run
while let Some(item) = transcript.next().await {
    let line = item?; // a TranscriptError is the stream's last item
    println!("{} {}", line.seq, line.line);
}
```

**Caveats.**
- `delta` events are never stored: only a live viewer on the run's node sees them. A stored log written by 0.36.2 or
  earlier can hold them, and stderr lines: the reader never gives those from the store.
- A line on stdout may be cut (`cut: true`, the runner's 15 KiB line cap). A live viewer gets it cut; only a reader
  that starts after the end gets the whole event from `/out/transcript.jsonl`.
- At most 32 follows at once per `AgentRuns` (`MAX_FOLLOWS`): a viewer past them reads as on another node. Each
  follow holds a Docker log stream while it watches. A runtime that cannot follow a log (`Unsupported`, such as
  Docker's log driver `none`) also reads as on another node.
- Errors: an `Unavailable` of the output store, a `DaemonUnavailable` of the runtime, an unavailable actors' store, or
  a broken follow is tried again after 1 s, doubling to 30 s; the sixth in a row, and any other error at once, is the
  stream's last item. The viewer then reads again from its last `seq`. The call itself fails only when the first read
  of the run fails or the key is not valid.
- The stream must not be read inside an actor turn: it waits as long as the run works.
- The SSE route comes with `agent-transcript-route`.

## 3. Architecture rows

**Where.** `docs/architecture.md`, the table of crates: the `cicada-sandbox` row and the `cicada-agents` row.
**Text.** `cicada-sandbox`: replace "No door or transcript store yet" with "No door yet; the transcript is the agent
container's archived log (ADR 0103, `adr/0103-transcripts-are-the-archived-container-log.md`)". `cicada-agents`:
add, after the run's description: "`AgentRuns` stores its containers' logs without `delta` events (through the
container actor and `archiver()`, a `LogArchiver`), and `transcript()` reads a run's events from a `seq`: after the end
from `/out/transcript.jsonl`, while it runs from the store and, on the run's node, a follow of the container, at most
32 per `AgentRuns`, else from the store every interval (ADR 0103)."

## 4. Operations

**Where.** `docs/operations.md`, `Containers and Docker placement` (or wherever agent runs are operated).
**Text.** A node that serves transcripts of runs on its own Docker holds one Docker log stream per live viewer, at most
32. Other nodes see events at the archiver's interval, more while it backs off.

## Blocking

None.

## Status

Ran: `cargo fmt --all --check` (clean); `cargo clippy --workspace --all-targets -- -D warnings` (clean);
`cargo test --workspace` (4104 passed, 1 failed: a link in this handoff, fixed and rerun: `--test docs` 11 passed);
`cargo test -p cicada-examples --test skill` (18 passed); `cargo test -p cicada-agents --all-features` (all pass, 15 of
them in `tests/transcript.rs`); `CICADA_E2E=1 CICADA_E2E_ONLY=AgentRunDockerTest cargo test -p cicada-e2e` (5 steps
pass); `openspec validate agent-transcripts --strict` (valid). PostgreSQL tests were not run (`CICADA_PG_URL` unset;
the change touches no store backend). All prose above is proposed text; nothing protected was edited.
`e2e/README.md` (not protected) names the new E2E step.

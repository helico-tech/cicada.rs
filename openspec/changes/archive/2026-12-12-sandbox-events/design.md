# Design

The first part of the agent sandbox (ADR 0097, part 8 and the traits): a new crate `cicada-sandbox` with the event
model, the `Harness` trait and two harnesses, tested without Docker and without Claude Code installed. It depends on
no Cicada crate, as a static Linux binary will be built from it (`sandbox-runner`). No existing crate changes. ADR
0097 decided the event in outline; this design settles its JSON, so no new ADR. Version: a minor, nothing breaks.

## Decisions

1. **The event's JSON.** One object per event, the kind as a tag and its fields beside it:

   ```json
   {"seq": 4, "time": "2026-12-12T10:00:01.250Z", "kind": "toolCall", "item": "toolu_01", "name": "Read",
    "input": {"file_path": "/work/a.rs"}}
   ```

   `seq` from 1 without gaps per run; `time` RFC 3339 in UTC with milliseconds, when the harness read it; `item` and
   `parent` only with a value (`parent` is the item of the subagent call the event runs inside). Kinds and their
   fields: `started {program}`, `message {role, text}` (role `assistant` or `user`; item: the message id),
   `thought {text}` (item: the message id), `toolCall {name, input}` and `toolResult {output, isError}` (item: the
   tool use id; `output` is JSON as the program gave it, a string or a list of blocks), `progress {text, stream}`
   (`out` or `err`), `usage {inputTokens, outputTokens, cacheReadTokens, cacheWriteTokens, costUsd?}`,
   `delta {text, of}` (`of`: `message` or `thought`; live only, never stored, so a stored transcript has gaps in `seq`
   where the deltas were), `ended {exitCode?, reason?, session?, model?}`. ACP's `session/update` maps onto it later:
   `agent_message_chunk` to `delta` then `message`, `agent_thought_chunk` to `thought`, `tool_call` to `toolCall`,
   `tool_call_update` (completed or failed) to `toolResult`, `plan` to `progress`, `toolCallId` to `item`. Not taken:
   a nested `data` object (one more level for every reader); the program's own line in each event (ADR 0097 part 8
   names it; review note): it doubles a line against Docker's 16 KiB split, and the program's session file kept in
   `/out` (ADR 0097 part 4) holds every line. The line cap and its `cut` mark stay with `sandbox-runner`.

2. **Rust shape.** `AgentEvent { seq, time, item, parent, body: EventBody }` with `body` flattened, and `EventBody` an
   enum tagged `kind`, `#[non_exhaustive]`. A reader keeps a kind it does not know (review Q1: a newer image on an
   older node): it decodes as `EventBody::Unknown { kind, fields }` and encodes back as it came, so a follower stores
   and serves it. `EventBody::is_stored()` is false for `delta` only.

3. **Usage is totals so far.** `usage` carries the run's totals at that point; `costUsd` (a JSON number) only when the
   program reports a cost: Claude Code does, a `Command` never. Claude Code emits one `usage` from its `result` line.
   The budget is not counted here: the door counts it (`sandbox-door-llm`). Not taken: usage per API call (Claude
   Code repeats a message's usage on each partial line, so counting it is error-prone, and nobody needs it yet).

4. **The trait.** `#[async_trait] Harness: Send + Sync` (so `dyn Harness` works) with `fn name(&self) -> &'static str`
   (`claudeCode` or `command`, as `started.program` and `sandbox-runner`'s `run.json` spell them)
   and `async fn run(&self, ctx: &RunContext, events: &mut dyn EventSink) -> Result<HarnessEnd, HarnessError>`. Every
   harness emits `started {program}` as soon as its program has started, and `ended` last after it exited (review
   B1): a program that exits before its first line still has both. A program that cannot start emits nothing and
   returns `HarnessError`; a failed `emit` kills the program and returns that error. The program gets the prompt on
   stdin, which is then closed (review B2: an argument starting with `-` is read as an option, and Linux caps one
   argument or variable at 128 KiB); it is killed when the run's future is dropped. Output is read as lossy UTF-8.
   `RunContext` (`#[non_exhaustive]`, a builder) holds the folder to run in, the prompt and extra environment;
   `sandbox-runner` adds the door's URL and token. `HarnessEnd { exit_code, session, model, usage, reason }`.
   `EventSink::emit(&mut self, draft: Draft) -> Result<(), HarnessError>` is sync; a `Draft` is an event without
   `seq` and `time`. `Sequence` stamps drafts (`seq` from 1, `time` now), so every sink numbers the same way; the
   ready-made `Recorder` keeps stamped events in memory, for tests. Not taken: numbering in each harness (the runner's
   own events would race them); holding events until Claude Code's `init` (a buffer for one field).

5. **`ClaudeCode`** (`program`, default `claude`; `model`, `max_turns`, both optional) runs `program -p
   --output-format stream-json --verbose --include-partial-messages` (plus `--model`, `--max-turns`) in the folder with
   the prompt on stdin, and maps each stdout line: `system`/`init` gives no event but keeps the session and model for
   `ended`; each block of an `assistant` line gives `message`, `thought` or `toolCall`; each `tool_result` block of a
   `user` line gives `toolResult`, and each text block `message` with role `user`; `stream_event` text and thinking
   deltas give `delta` (item: the message id of its `message_start`); `result` gives `usage`, and its subtype is
   `ended`'s `reason` after the process exits. `parent_tool_use_id` becomes `parent`. A line it does not know gives no
   event; a line that is not JSON, and each stderr line, gives `progress`. The mapping is a pure parser with its state
   (`ClaudeCodeParser`), tested line by line.

6. **`Command`** (`argv`) runs the program in the folder with the prompt on stdin, and emits `started {program:
   "command"}`, each stdout and stderr line as `progress` (the lines of one stream in order; the two streams
   interleave as read), and `ended {exitCode}`. A non-zero exit is not an error of the harness: it is in `HarnessEnd`.

7. **Recorded streams**, in `crates/cicada-sandbox/tests/recordings/` (not `fixtures/`, which the release packages
   with a fixed list). Recorded once with Claude Code 2.1.346 (`claude -p` with Haiku, a prompt that reads a file;
   and one that stops at `--max-turns 1`), in an empty folder with `--setting-sources project`, `--strict-mcp-config`
   and an empty MCP config, so no hook, plugin or MCP server of the recording machine runs or shows. The `init` line is
   cut to the fields the parser reads, and every path becomes `/work`: no path, account or local setup of that
   machine is committed. A note next to them names the version, the command and the cuts. The harness test runs a
   script that prints a recording in place of `claude`.

## Breakage

- Nothing breaks: a new crate in the workspace, added to the crate list of `scripts/ci/dependency-trees.sh`.
- Handoff: the map row of `AGENTS.md` and `docs/architecture.md` (the crate), and a short section of the containers
  guide or a new sandbox guide when `agent-run` gives it a user; until then the crate's rustdoc is the reference.

## Design review

Round 1 (`sandbox-events.design.1`, not yet): B1 `started` when the program starts, session and model in `ended`, a
scenario for an early exit (decision 4); B2 the prompt on stdin (decisions 4 to 6). Q1 decided in the loop: a reader
keeps an unknown kind (decision 2). Notes taken: `delta`'s `of`, the gaps in `seq`, `toolResult`'s item and output,
`cut` left to `sandbox-runner`, `raw` dropped, `dependency-trees.sh`, recordings outside `fixtures/`, the order of
`Command`'s streams, lossy UTF-8, `async_trait`, kill on drop.

# Docs handoff for sandbox-events

Version: 0.35.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A new crate, `crates/cicada-sandbox`, the runner library of the agent sandbox (ADR 0097). It depends on no Cicada
crate. Its public items: `AgentEvent`, `EventBody` (with `Unknown` and `is_stored`), `Role`, `Stream`, `DeltaOf`,
`Usage`, `Draft`, `Sequence`, `EventSink`, `Recorder`, the `Harness` trait, `RunContext`, `HarnessEnd`,
`HarnessError`, `Command`, `ClaudeCode` and `ClaudeCodeParser`. No guide has a user for it yet: `agent-run` gives it
one. Until then the crate's rustdoc is the reference. Proven by the unit tests in `src/event.rs`, `src/command.rs` and
`src/claude_code.rs`, and by `tests/claude_code.rs` on the streams in `tests/recordings/` (recorded with Claude Code
2.1.346; their `README.md` names the command and the cuts). No guarantee row changes.

## 1. The crate in the map

**Where.** `AGENTS.md`, `Map`: a row after `crates/cicada-conformance`.
**Text.** `crates/cicada-sandbox` | The agent sandbox's runner library (ADR 0097), with no Cicada crate in it: `event`
(`AgentEvent`, its kinds `EventBody` with `Unknown`, `Usage`, `Draft`, `Sequence`, `EventSink`, `Recorder`),
`harness` (the `Harness` trait, `RunContext`, `HarnessEnd`, and the process loop the harnesses share), `command` (the
`Command` harness), `claude_code` (`ClaudeCode` and `ClaudeCodeParser` of Claude Code's `stream-json`), `error`
(`HarnessError`); `tests/recordings`, recorded Claude Code streams with a note on how they were made.
**Caveats.** None.

## 2. The crate in the architecture

**Where.** `docs/architecture.md`, where the crates are listed (next to `cicada-containers`).
**Text.** `cicada-sandbox` is the part of the agent sandbox that runs inside the agent's container. It turns what an
agent program does into `AgentEvent`s: one JSON object per event, a `seq` per run from 1 without gaps, and a `kind`.
A `delta` is live only and never stored, so a stored transcript has gaps in `seq` where the deltas were. A reader keeps
a kind it does not know. A `Harness` runs one agent program to its end with the prompt on stdin, and emits `started`
once the program runs and `ended` last. It depends on no Cicada crate.
**Caveats.** No runner, door or transcript store yet: `sandbox-runner` and later changes add them.

## 3. A sandbox guide (later)

**Where.** A short section of `docs/guide/containers.md`, or a new sandbox guide, when `agent-run` gives the crate a
user.
**Text.** Not yet: write it from `agent-run`'s handoff.
**Caveats.** Users must not build on the exact `stream-json` lines of Claude Code: the parser maps what it knows, and
gives no event for a line of an unknown type.

## Blocking

None.

## Status

Ran `cargo test -p cicada-sandbox --all-features`, `cargo clippy -p cicada-sandbox --all-targets --all-features
-- -D warnings`, `cargo fmt --all --check`, `cargo test -p cicada-examples --test docs`, `bash
scripts/ci/dependency-trees.sh` and `openspec validate sandbox-events --strict`; results in the builder's report. All
items above are proposed text; no prose is written yet.

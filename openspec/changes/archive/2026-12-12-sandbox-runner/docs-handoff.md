# Docs handoff for sandbox-runner

Version: 0.36.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`cicada-sandbox` gets a binary, `cicada-sandbox`, with one command, `run`: the program inside an agent's container
(ADR 0097, parts 4, 6, 8 and 11). New public items: the module `runner` (Unix only: `run`, `Folders`, `LINE_CAP`),
`RunFile`, `HarnessSpec`, `Checkout`, `RunnerEnd`, `Outcome`, `AgentEvent::cut`, `ClaudeCode::extra_args` and
`ClaudeCode::arg`. The binary needs the default feature `cli` (its command line, `clap`); a library user such as the
node's crate depends with `default-features = false` and does not build it. Two behaviours of the library change: a known event kind whose fields do not match this version
now decodes as `EventBody::Unknown` (kept, not refused; an unknown `delta` is still never stored), and a harness kills
its program's process group as soon as the program exits, so a process of that group left holding stdout or stderr no
longer keeps the run open. **BREAKING** for code that builds `AgentEvent` by all its fields (add `cut: false`). Proven by
`crates/cicada-sandbox/tests/runner.rs` (the binary through every scenario of the spec), the unit tests of
`src/runner.rs`, `src/run_file.rs`, `src/event.rs` and `src/command.rs`. No guarantee row changes. No guide has a user
for the crate yet: `agent-run` runs the agent container, `agent-image` builds the image and runs the binary in Docker,
and their handoffs give the guide.

Checked once with the local Claude Code 2.1.346 (no API call: the machine was not logged in under a fresh
`CLAUDE_CONFIG_DIR`, and `/context` is answered locally): with `--setting-sources user`, the import line
`@<work>/CLAUDE.md` in the config folder's `CLAUDE.md` is followed (the checkout's file is listed as a user memory
file), without it the checkout's `CLAUDE.md` is not read, and the checkout's `.claude/skills` and `.claude/agents` are
not loaded; the config folder's `skills/` are. The session file lands at `<config>/projects/<cwd with / as ->/
<session>.jsonl`. So the design's fallback (appending the text) was not needed.

## 1. The crate in the map

**Where.** `AGENTS.md`, `Map`: the row of `crates/cicada-sandbox` (proposed in `sandbox-events`' handoff, item 1).
**Text.** `crates/cicada-sandbox` | The agent sandbox's runner (ADR 0097), with no Cicada crate in it: `event`,
`harness`, `command`, `claude_code`, `error` as before; `run_file` (`RunFile`, `/in/run.json`, and `RunnerEnd` with
`Outcome`, `/out/end.json`); `runner` (Unix: `cicada-sandbox run`, the checkout, Claude Code's config, the capped
stdout and the transcript, the session copy, the result check and the stop); `src/main.rs`, the binary;
`tests/runner.rs`, the binary through every scenario; `tests/recordings`, recorded Claude Code streams.
**Caveats.** None.

## 2. The crate in the architecture

**Where.** `docs/architecture.md`, the `cicada-sandbox` paragraph proposed in `sandbox-events`' handoff, item 2.
**Text.** Add: the binary `cicada-sandbox run` is the container contract of the agent: it reads `/in/run.json`, prepares
`/work`, runs the harness, writes each event as one JSON line of at most 15 KiB on stdout (a larger one is cut and
marked `cut`) and every stored event whole to `/out/transcript.jsonl`, and writes `/out/end.json` last with an exit
code per outcome. Nothing the agent started runs after the program: the runner, as process 1 of the container, kills
every other process before it checks the result.
**Caveats.** The agent can write `/out/result.json` while it runs, so the node checks the result again (`agent-run`).

## 3. The container contract, for the sandbox guide (later)

**Where.** The sandbox section that `sandbox-events`' handoff (item 3) plans, when `agent-run` gives the crate a user.
**Text.**

- `/in` (read only): `run.json` (`{"format": 1, "harness": {"kind": "claudeCode", "model": …, "maxTurns": …}` or
  `{"kind": "command", "argv": [...]}`, `"prompt"`, optional `"checkout": {"from", "commit"}` and `"outputSchema"`),
  `instructions/*.md` (joined in name order) and `skills/<name>/`. Another `format` or an unknown field is refused.
- `/work`: the checkout of `commit` from the read-only mount `from`, detached; empty without a checkout.
- `/out`: `transcript.jsonl` (every event but `delta`, whole), `session/<session>.jsonl` (Claude Code's own session
  file, to continue the run later), `result.json` (written by the agent; checked against `outputSchema`, draft
  2020-12, nothing loaded from outside) and `end.json`, written last by the runner over anything the agent wrote:
  `outcome`, `exitCode` (the program's), `reason`, `session`, `model`, `usage`, `lastSeq`, `message`.
- Outcomes and exit codes: 0 `completed`, 2 `badInput` (before the program starts), 3 `programFailed` (could not
  start, a non-zero exit, a signal, or a Claude Code reason other than `success` such as `error_max_turns`), 4
  `invalidOutput` (with a schema: `result.json` missing, not JSON or not matching), 5 `stopped`, 6 `runnerFailed` (the
  runner's own I/O, a panic, or a usage error of the command line; the cause on stderr). The first that applies, in
  the order stopped, bad input, program failed, invalid output.
- Claude Code runs with a config folder of the run's own (`CLAUDE_CONFIG_DIR`): nothing of the image's home counts,
  a repository's `.claude/` settings, skills and agents are not read (`--setting-sources user`), and its `CLAUDE.md`
  is read after the run's instructions. Permission prompts are off (`bypassPermissions`); the container is the
  boundary, and Claude Code needs a user that is not root for it.
- A stop: the container actor's SIGTERM and 10 seconds before SIGKILL (ADR 0066). The runner, as process 1, sends every
  other process SIGTERM, 3 seconds later SIGKILL, keeps the session and writes `stopped`; not as process 1 it drops
  the run, which kills the program's group at once.

**Caveats.** The runner must be process 1 of the container (the image's entrypoint, without `--init`) for its kill of
every left process; otherwise only the program's process group is killed, and a process that starts a session of its
own (`setsid`) survives. As process 1 too, the kill of every other process comes only once the program's stdout and
stderr are closed: a process that left the group and holds them keeps the run open until it closes them or the run is
stopped (its time limit), as the program itself could. The kill still comes before the session copy and the result
check, so nothing changes `/out` after the check. The import of the
checkout's `CLAUDE.md` uses the work folder's path, which must have no spaces (`/work` has none). The image and its
Dockerfile stage come with `agent-image`.

## Blocking

None.

## Status

Ran, on the final head: `cargo test -p cicada-sandbox --all-features` (5 runs: 36 unit, 6 + 21 integration and 8 doc
tests each, all passed), `cargo clippy -p cicada-sandbox --all-targets --all-features -- -D warnings`, `cargo clippy
--workspace --all-targets -- -D warnings`, `cargo fmt --all --check`, `cargo check -p cicada-sandbox --all-targets
--target aarch64-linux-android` (the Linux-only wait), `bash scripts/ci/dependency-trees.sh`, `cargo deny check
advisories`, `cargo test -p cicada-examples --test docs` and `openspec validate sandbox-runner --strict`; results in
the builder's report. All items above are proposed text; no prose is written yet.

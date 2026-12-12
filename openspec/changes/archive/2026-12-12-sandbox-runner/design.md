# Design

The binary `cicada-sandbox` gets its first command, `run`: inside the agent's container it reads the run's file,
prepares `/work` and the agent program's config, runs the harness of `sandbox-events`, streams events on stdout,
keeps the whole transcript and the program's session in `/out`, checks the result, and writes how it ended. It is the
container contract of ADR 0097 (parts 4, 6, 8 and 11). No Cicada crate changes; `cicada-sandbox` stays free of
Cicada crates. Version: a minor, nothing breaks.

## Decisions

1. **`/in/run.json`** (`RunFile`, written by the run of `agent-run`; container paths, no secret):

   ```json
   {"format": 1, "harness": {"kind": "claudeCode", "model": "claude-sonnet-5-5", "maxTurns": 40},
    "prompt": "Fix the failing test", "checkout": {"from": "/mnt/repo", "commit": "4f2a…"},
    "outputSchema": {"type": "object", "required": ["summary"]}}
   ```

   `harness` is `claudeCode {model?, maxTurns?}` or `command {argv}` (the names `Harness::name()` gives and `started`
   carries); `checkout` and `outputSchema` are optional. A `format` other than 1 is refused. A field the runner does
   not know is refused too (review B3); a later change that adds an optional field keeps `format` 1, and the node
   leaves an unset optional field out, so an older image fails only on a run that uses something new. Instructions
   are the files `/in/instructions/*.md` (in name order) and skills the folders `/in/skills/<name>/`: the container
   job's inputs put them there. The paths `/in`, `/out` and `/work` are flags with those defaults, for tests.

2. **Before the program.** The runner checks that `/out` is a writable folder and creates `/work` when missing (the
   image makes both, owned by the agent's user); compiles the output schema (`jsonschema`, draft 2020-12, no remote
   references, as `cicada-axum`'s check: review B4); and clones the checkout: `git clone --no-hardlinks <from> /work`,
   `git -C /work checkout --detach <commit>`, with `safe.directory` for the mount, which stays read-only. Any failure
   here ends the run as `badInput` before the program starts.

3. **Claude Code's config.** A config folder of its own (`CLAUDE_CONFIG_DIR`, fresh under the temporary folder), so
   nothing of the image's home counts: `settings.json` (env `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`),
   `CLAUDE.md` from the instruction files joined in order, and `skills/` from `/in/skills`. The harness runs with
   `--setting-sources user` (a repository's `.claude/settings.json` cannot change the rules) and
   `--permission-mode bypassPermissions` (the container is the boundary; the image runs as a user that is not root,
   as Claude Code requires for it). A checkout's `CLAUDE.md` counts as instructions (review Q1, decided in the loop),
   its skills and subagents do not: when `/work/CLAUDE.md` exists, the runner ends its own `CLAUDE.md` with the import
   line `@/work/CLAUDE.md`, so Claude Code reads it with its own imports. The builder checks once with the local
   Claude Code 2.1.346 (Haiku, set up as `sandbox-events` records) that the import is followed and where the session
   file lands under `CLAUDE_CONFIG_DIR`; if the import is not followed, the runner appends the file's text instead,
   without its imports. `ClaudeCode` gains `extra_args`, and the runner's environment goes through `RunContext`.

4. **Stdout lines have a cap.** Each event is one JSON line of at most 15 KiB (Docker splits at 16 KiB). An event over
   the cap gets `"cut": true` and its long fields (`text`, `input`, `output`) cut, at a character boundary, to fit;
   `input` and `output` become the start of their JSON text. `AgentEvent` gains `cut` (written only when true). The
   whole event, with the same `seq`, goes to `/out/transcript.jsonl`, which holds every stored kind (no `delta`).
   The runner's own steps (the checkout) are `progress` events.

5. **After the program, nothing else runs (review B2).** The program runs in a process group of its own. When it has
   exited and its output is closed (a process that left its group and holds the output keeps the run open until a
   stop, as the program itself could: code review round 1), the runner kills what is left: as process 1 of its container, every other process (`kill(-1, SIGKILL)`),
   so a process the agent detached cannot change `/out` after the check; otherwise (tests) the program's group. Then
   it copies the session file (`<config>/projects/*/<session>.jsonl` to `/out/session/<session>.jsonl`; none for a
   command), checks the result, and writes `end.json` last, over anything the agent wrote there. The agent can still
   write `/out/result.json` and `/out/end.json` while it runs, so `agent-run` checks the result again on the node.

6. **A stop (review B1).** The container actor stops a run with SIGTERM and 10 seconds before SIGKILL (ADR 0066).
   The runner handles SIGTERM itself, which also works as process 1: it sends SIGTERM to every other process
   (`kill(-1)`), then SIGKILL after 3 seconds, then does what decision 5 says, with the outcome `stopped`, within the
   10 seconds. Not as process 1 (tests), it drops the run, which kills the program's group (`sandbox-process-group`).

7. **How it ended.** `/out/end.json` (`RunnerEnd {outcome, exitCode, reason, session, model, usage, lastSeq,
   message}`) and the exit code: 0 `completed`; 2 `badInput`; 3 `programFailed`; 4 `invalidOutput`; 5 `stopped`; 6
   `runnerFailed` (its own I/O error, a panic or a usage error of its command line; `end.json` when it can, and the
   cause on stderr). The first that
   applies wins: `stopped`, `badInput`, `programFailed` (a harness error, a non-zero exit, or a Claude Code result
   whose reason is not `success`, such as `error_max_turns`, even with a valid result), `invalidOutput` (with a
   schema, `/out/result.json` missing or invalid), `completed`. Without a schema the result is not read.

8. **The image is `agent-run`'s (review note 3).** The Dockerfile stage that builds a static binary, the example agent
   image and the build of both in E2E move to `agent-run`, the first change that runs the binary in Docker; publishing
   an image is not in the line (review Q2): a user builds it from the tag.

## Breakage

- Nothing breaks. `cicada-sandbox` gains a binary target and the dependencies `clap`, `jsonschema` and a small one
  for signals and process groups if `tokio` and `std` do not cover them (`nix` or `libc`, workspace if present).
- Handoff: the container contract (`/in`, `/work`, `/out` and `end.json`, the outcomes and exit codes, the stop), for
  the guide `agent-run` will give a user; `AGENTS.md` map row of the crate.

## Design review

Round 1 (`sandbox-runner.design.1`, not yet): B1 a stop (decision 6); B2 the leftover processes and the result checked
again on the node (decision 5); B3 unknown fields refused, `format` kept (decision 1); B4 the schema compiled first
(decision 2). Notes taken: the checkout's `CLAUDE.md` by import, `--permission-mode`, the folders, the order of
outcomes, the name `claudeCode`; the image moves to `agent-run`. Q1 and Q2 decided in the loop (decisions 3 and 8).

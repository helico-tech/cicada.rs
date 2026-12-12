# Tasks

Normal lane. Version: the one the loop names. Follow `design.md`; the spec is `specs/sandbox-runner`. Built after
`sandbox-events` landed, in its crate `cicada-sandbox`.

- [x] 1. **The binary and its file.** Decisions 1, 2 and 7: the binary target `cicada-sandbox` with the command `run`
  (`clap`; flags for `/in`, `/out`, `/work`); `RunFile` with `deny_unknown_fields`; the checks before the program (the
  folders, the schema, the checkout with `git`); `RunnerEnd`, `end.json` and the exit codes in their order of
  precedence. Verify: tests for every scenario of "The runner reads one file" and "The runner prepares the work
  folder" (a Git repository made in a temporary folder), with `Command` programs.
- [x] 2. **Claude Code's config.** Decision 3: the config folder, `settings.json`, `CLAUDE.md` with the checkout's
  import, `skills/`, `--setting-sources user`, `--permission-mode bypassPermissions`, `ClaudeCode::extra_args`, the
  environment through `RunContext`. Check once with the local Claude Code 2.1.346 as the design says (Haiku, no API
  call beyond that one run, nothing of this machine committed), and take the design's fallback if the import is not
  followed; write what you found in the handoff. Verify: tests for "Claude Code gets the run's own config" with a
  script in place of `claude` that prints its arguments and the config folder's files.
- [x] 3. **Events and the session.** Decisions 4 and 5: the stdout cap with `cut` (`AgentEvent` gains `cut`),
  `/out/transcript.jsonl`, the session copy. Verify: tests for "Events go to stdout and the transcript" and "A Claude
  Code session is kept".
- [x] 4. **The end of the program and a stop.** Decisions 5 and 6: the program's process group, the kill of what is
  left (`kill(-1)` only as process 1), the result check, SIGTERM. Verify: tests for "Nothing runs after the program",
  "A stop ends the run cleanly" (the runner as a child process of the test, sent SIGTERM) and every scenario of "The
  runner reports how the run ended". Never call `kill(-1)` in a test.
- [x] 5. **Findings of `sandbox-events`'s code review** (2026-12-12), in this crate: (a) and (b), the process group and the
  closed stdin, went to `sandbox-process-group` (landed before this change; use its group and `nix`); (c) decide on purpose and say in the rustdoc of `EventBody` whether an
  event of a known kind with fields this reader does not know (a new `role`, `stream` or `of` value) is refused or
  kept as `Unknown`; the design's Q1 wanted newer events kept, and a bad `delta` must still never be stored;
  (d) `scripts/ci/dependency-trees.sh` checks that `cicada-sandbox` depends on no Cicada crate; (e) the recordings'
  `request_id` values become made-up ones, and the recordings' note says so; (f) from `sandbox-process-group`'s code
  review: `drive` races the prompt's write against the program's exit and drops the writer when the program exits, so
  a background process that holds stdin open without reading cannot hang the run, and the group guard kills before the
  program is reaped where it can, so the group id cannot be reused in between. Verify: `bash
  scripts/ci/dependency-trees.sh`; a test of a program that exits without reading a prompt larger than the pipe while a
  child holds stdin.
- [x] 6. **Changelog, handoff and finishing checks** (ADR 0083: no gate). `CHANGELOG.md` under the loop's version,
  Added; `docs-handoff.md` from the design's Breakage section. `cargo fmt --all --check`; `cargo clippy --workspace
  --all-targets`; `cargo test -p cicada-sandbox`; `cargo deny check advisories` if a dependency was added;
  `cargo test -p cicada-examples --test docs`; `openspec validate sandbox-runner --strict`. Commit.

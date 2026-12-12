# Tasks

Normal lane. Version: the one the loop names. Follow `design.md`; the spec is `specs/sandbox-events`. A new crate,
`crates/cicada-sandbox`, that depends on no Cicada crate.

- [x] 1. **The crate and the event.** Decisions 1 to 3: the crate in the workspace (workspace lints, `missing_docs`)
  and in the crate list of `scripts/ci/dependency-trees.sh`; `AgentEvent`, `EventBody` (with `Unknown`), `Usage`,
  `Draft`, `Sequence`, `EventSink` and `Recorder`. Verify: tests for every scenario of "An agent event has one JSON
  shape" and "Events are numbered from 1 without gaps", a round trip of each kind. Run `cargo test -p cicada-sandbox`.
- [x] 2. **The trait and `Command`.** Decisions 4 and 6: `Harness`, `RunContext`, `HarnessEnd`, `HarnessError`, and
  `Command` (prompt on stdin, lossy UTF-8, kill on drop). Verify: tests for every scenario of "The command harness
  reports its output", with `sh -c` programs in a temporary folder.
- [x] 3. **`ClaudeCode`.** Decision 5: `ClaudeCodeParser` and the harness. Verify: parser tests line by line (each
  kind, `parent`, a delta of a thought, an unknown line, a line that is not JSON), and harness tests for every scenario
  of "The Claude Code harness maps its stream", running a script that prints a recording.
- [x] 4. **Recordings.** Decision 7: record the two streams with the local Claude Code 2.1.346 as the design says
  (Haiku, an empty folder under `.claude/worktrees/` or the scratchpad, `--setting-sources project`,
  `--strict-mcp-config`, an empty MCP config, the prompt on stdin), cut and rewrite them, and write the note. Check
  that no path, user name, email or local MCP server, plugin or hook name of this machine is left (`grep` the files).
  If Claude Code is missing or the recording fails, stop and report.
- [ ] 5. **Changelog, handoff and finishing checks** (ADR 0083: no gate). `CHANGELOG.md` under the loop's version,
  Added; `docs-handoff.md` (template in `.claude/skills/change-loop/builder.md`) from the design's Breakage section.
  `cargo fmt --all --check`; `cargo clippy --workspace --all-targets`; `cargo test -p cicada-sandbox`;
  `cargo test -p cicada-examples --test docs`; `bash scripts/ci/dependency-trees.sh` if it runs alone;
  `openspec validate sandbox-events --strict`. Commit.

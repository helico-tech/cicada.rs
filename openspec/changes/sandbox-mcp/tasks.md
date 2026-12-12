# Tasks

Normal lane. Version: the one the loop names. Follow `design.md`; the spec is `specs/sandbox-mcp`. Built after
`sandbox-runner` landed, in `cicada-sandbox`.

- [ ] 1. **The server.** Decision 1: the command `mcp` (with the run's paths), JSON-RPC over stdio, the methods, the
  error codes, notifications. Verify: tests for "The sandbox has a local MCP server" that feed lines to the server
  and read its answers, each error code and an ignored notification included.
- [ ] 2. **`submit_result`.** Decision 2: the tool schema with rewritten `$ref`s, the check on a large stack, the 20
  problems, the partial file and the rename; the runner removes a partial file at the end, and adds the line to its
  `CLAUDE.md` with a schema. Verify: tests for every scenario of "A result is checked when it is submitted", one with
  a schema made by schemars.
- [ ] 3. **`report_progress` and `add_artifact`.** Decisions 3 and 4: the tools, and the runner's `progress` on a
  successful result of `mcp__cicada__report_progress`. Verify: tests for "An artifact comes from the work folder"
  (each refusal, a symlink out of `/work`, a 101st file) and "Progress reaches the event stream".
- [ ] 4. **Registration and the check with Claude Code.** Decisions 5 and 6: the MCP config and `--strict-mcp-config`;
  then the one run with the local Claude Code 2.1.346 as the design says, its findings in the handoff, and the
  design's fallback if the API refuses the rewritten `$ref`. Verify: a test for "The runner registers the server".
- [ ] 5. **Changelog, handoff and finishing checks** (ADR 0083: no gate). `CHANGELOG.md` under the loop's version,
  Added; `docs-handoff.md` from the design's Breakage section. `cargo fmt --all --check`; `cargo clippy --workspace
  --all-targets`; `cargo test -p cicada-sandbox`; `cargo test -p cicada-examples --test docs`;
  `openspec validate sandbox-mcp --strict`. Commit.

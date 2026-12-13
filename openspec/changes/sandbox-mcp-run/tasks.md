# Tasks

Normal lane. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (add to its
section; if 0.37.0 was released before this starts, raise the minor and `AGENTS_VERSION`). Follow `design.md`; the
specs are `specs/agent-run` and `specs/sandbox-runner`. Builds on `sandbox-mcp-catalog` (`Resolved.tools`,
`ResolvedServer`) and `sandbox-door-mcp` (`/mcp`, `DoorFile.mcp`, `DoorUsage.mcp`), landed before this starts.

- [x] 1. **The pinned Claude Code, recorded.** Decision 1, first, as the rest relies on it: `recording.md` in this
  change's folder, with what was run and seen, no raw system prompt, key or request record. Verify: `initialize` and
  `tools/list` reach the listener's `/mcp` directly with the bearer token; the protocol version, `GET /mcp`, and
  whether it waits for the list are written down. If it does not reach the listener directly, stop and report.
- [x] 2. **The credentials and the door's servers.** Decisions 2 and 3: the `secret` step for each server's secret, the
  key files, `IN_BYTES` over every key, `DoorRequest.mcp` into `/in/door.json`, `tool.invalid` for a server or a tool
  given twice. Verify: "The door gets the servers", "A missing credential", "A server without a secret", inputs over
  `IN_BYTES`, a replay, a host policy's server or tool given twice refused at the run's check.
- [x] 3. **Claude Code's config.** Decision 4: the server `door` beside `cicada`. Verify: "A run with a door", "A run
  without a door".
- [x] 4. **The end and E2E.** Decisions 5 and 6: `DoorRead::Read.mcp`, `RunEnd.mcp`, `ToolCalls`. Verify: "The end
  reports the calls", an old journal without `mcp`; the E2E of decision 6 in `AgentRunDockerTest`, with
  `CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture` (or the class's filter) on this Mac's Docker.
- [ ] 5. **Changelog, handoff and finishing checks.** `Added` entries, and the images' line of the Breakage section in
  the upgrade notes; the contract snapshots regenerated (`CICADA_UPDATE_CONTRACTS=true`; delete and record again an
  unreleased one the tool refuses). `docs-handoff.md` as the Breakage section says. `cargo fmt --all --check`;
  `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test --workspace`; `bash
  scripts/ci/feature-builds.sh`; `openspec validate sandbox-mcp-run --strict`; the E2E class `AgentRunDockerTest`.
  Commit.

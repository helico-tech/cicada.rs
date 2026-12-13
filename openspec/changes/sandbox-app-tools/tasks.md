# Tasks

Normal lane. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (add to its
section). Follow `design.md`; the spec is `specs/agent-run`. Crate: `cicada-agents` only; the route sits beside the
transcript's (`src/route.rs`, `AgentRuns::transcript_router`).

- [x] 1. **The provider.** Decision 1: `ToolProvider`, `ToolDef` (with its name rule), `ToolCall`, `ToolError`, their
  rustdoc (a call may arrive twice; building the provider in `App::http`'s closure with the system). Verify: a bad
  tool name is refused where a `ToolDef` is made; the rustdoc example compiles.
- [x] 2. **The route.** Decision 2: `AgentRuns::tools_router`, the MCP methods, the run from the path. Verify: "A call"
  with a percent-encoded key, "A provider's error", `initialize`, `tools/list`, an unknown tool `-32602`, another
  method `-32601`, `GET` `405`, a body over 4 MiB `413`.
- [x] 3. **The bearer.** Decision 3: the secret read and trimmed at each request, `503` and its log, the constant-time
  comparison. Verify: "A wrong bearer", "No usable secret" (missing, under 32 characters, empty, a failing store), a
  `FolderSecrets` file ending in a newline accepted, no `with_secrets` `503`, no log line with the value.
- [ ] 4. **Changelog, handoff and finishing checks.** `Added` entries; `docs-handoff.md` as the Breakage section says.
  `cargo fmt --all --check`; `cargo clippy -p cicada-agents --all-targets --all-features -- -D warnings`;
  `cargo test -p cicada-agents --all-features`; `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents --no-deps`;
  `bash scripts/ci/feature-builds.sh`; `openspec validate sandbox-app-tools --strict`. Commit.

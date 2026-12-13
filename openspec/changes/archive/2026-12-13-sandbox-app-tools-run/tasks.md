# Tasks

Normal lane. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (add to its
section; if 0.37.0 was released before this starts, raise the minor and `AGENTS_VERSION`). Follow `design.md`; the
specs are `specs/agent-spec`, `specs/agent-run` and `specs/sandbox-door`. Builds on `sandbox-app-tools` (the route),
`sandbox-door-mcp` and `sandbox-mcp-run` (the door's servers, the secret step, the key files), landed before this.

- [x] 1. **The catalog.** Decision 1: `AppToolsConfig`, `CatalogConfig.app`, `app/<tool>` resolved into `Resolved.app`
  with its marks, `tool.unknown`, the run's `tool.invalid` for `Resolved.app`. Verify: "An app tool", "No secret",
  "An app tool the catalog does not list", "A host policy's bad app section", a bad URL failing to load.
- [x] 2. **The door's server.** Decision 2: the door step's server `app` at the run's route; the door's `http` rule for
  `app` alone (`cicada-sandbox`). Verify: "The app's server" with and without a trailing `/`, "The app over HTTP",
  "Another server over HTTP".
- [x] 3. **Docker and the route's loose ends.** Decision 4: the unusable secret logged at most once a minute, the
  secret's name checked when built; verify both. Then decision 3 in `AgentRunDockerTest`. Verify: `CICADA_E2E=1 cargo
  test -p cicada-e2e -- --nocapture` (or the class's filter) on this Mac's Docker: `app__echo` listed and answered, a
  tool outside the list `-32602`, the end's count under `app/echo`.
- [x] 4. **`sandbox-mcp-run`'s loose ends.** Decision 5 (a) in the door and the route, (b) and (c) in the `secret`
  step. Verify: `server/discover` with `MCP-Protocol-Version: 2025-11-25` answered `-32601` by both; an empty secret
  and inputs over `IN_BYTES` by their pages ending `notStarted` (`door`) before the pools.
- [x] 5. **Changelog, handoff and finishing checks.** `Added` entries and the images' line in the upgrade notes; the
  contract snapshots recorded again (`CICADA_UPDATE_CONTRACTS=true`; delete and record again an unreleased one the
  tool refuses). `docs-handoff.md` as the Breakage section says. `cargo fmt --all --check`; `cargo clippy --workspace
  --all-targets -- -D warnings`; `cargo test --workspace`; `bash scripts/ci/feature-builds.sh`; `openspec validate
  sandbox-app-tools-run --strict`; the E2E class `AgentRunDockerTest`. Commit.
  Note: the new step `the_apps_tools_go_through_its_doors_mcp` passed in both runs of the class; the full
  `AgentRunDockerTest` waits for the fix of the door-end flake (a door's end not coming within 2 minutes, seen on `main`
  too), a change of its own that the batch gate runs after.

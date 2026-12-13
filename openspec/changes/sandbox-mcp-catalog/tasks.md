# Tasks

Normal lane. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (add to its
section; if 0.37.0 was released before this starts, raise the minor and `AGENTS_VERSION`). Follow `design.md`; the
specs are `specs/agent-spec` and `specs/agent-run`. Crate: `cicada-agents`. Builds on `sandbox-egress-catalog`
(`Marks`, `Mark`, the rules' order) and `sandbox-server-tools` (`trifecta` last), landed before this starts.

- [x] 1. **The catalog's servers.** Decision 1 and decision 3's required marks: `McpServerConfig`, `McpToolConfig`,
  `CatalogConfig.mcp`, their checks when the catalog is made. Verify: "A bad server" (each cause), the TOML form.
- [x] 2. **The spec's tools.** Decision 2: `RunSpec.tools`, `tool.name` then `tool.harness` after `egress.harness`.
  Verify: "A bad tool name", "A command run with tools", the JSON with and without `tools`.
- [x] 3. **The resolution and the marks.** Decisions 2 to 4: `tool.unknown` after `egress.unknown`, a repeat used once,
  the tools' marks in `Marks`, `ResolvedServer` and `Resolved.tools`. Verify: "A listed tool", "An unknown tool", "A
  tool that brings all three".
- [x] 4. **The run's check and the rules' list.** Decision 4: `tool.invalid` at the run's check step; the list on
  `Refusal` with the four new rules in their places. Verify: "A host's policy gives a bad server"; `cargo doc -p
  cicada-agents --no-deps` with `-D warnings`.
- [ ] 5. **Changelog, handoff and finishing checks.** `Added` entries, and if a release came between, a line that a
  spec's tools reach no agent until `sandbox-mcp-run`; the contract snapshots regenerated
  (`CICADA_UPDATE_CONTRACTS=true`; delete and record again an unreleased one the tool refuses). `docs-handoff.md` as
  the Breakage section says. `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`;
  `cargo test --workspace`; `bash scripts/ci/feature-builds.sh`; `openspec validate sandbox-mcp-catalog --strict`.
  Commit.

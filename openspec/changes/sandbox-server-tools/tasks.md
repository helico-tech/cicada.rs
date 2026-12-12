# Tasks

Normal lane. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (add to its
section; if 0.37.0 was released before this starts, raise the minor and `AGENTS_VERSION`). Follow `design.md`; the
spec is `specs/agent-spec`. Crate: `cicada-agents`. Builds on `sandbox-egress-catalog` (`Marks`, the `trifecta` rule)
and `sandbox-egress-run` (`DoorRequest`), landed before this starts.

- [ ] 1. **The catalog's server tools.** Decision 1: `ServerToolConfig`, `LlmConfig.server_tools`, the key rule and no
  key the start of another, the default marks. Verify: "A bad server tool in the catalog", the TOML form with its
  default marks.
- [ ] 2. **The spec and the answer.** Decisions 2 and 3: `HarnessSpec::ClaudeCode.server_tools`, `llm.serverTool`
  after `llm.model`, a repeat used once, `ResolvedLlm.server_tools` and `ResolvedLlm::server_tools(config, names)`,
  the door's inputs, the run's check (`llm.invalid`). Verify: "A server tool the catalog names", "An unknown server
  tool", "A host's policy gives a bad server tool", the door's `serverTools`.
- [ ] 3. **The rule.** Decision 4: the server tools' marks in `Marks`, and `trifecta` moved to the catalog's last rule.
  Verify: "A server tool with private data", the same resolving with the mount marked `[]`, an unknown model with the
  three marks refused `llm.model`.
- [ ] 4. **The rules' list.** The list on `Refusal` (rustdoc) with `llm.serverTool` and `trifecta` last. Verify: `cargo
  doc -p cicada-agents --no-deps` with `-D warnings`.
- [ ] 5. **Changelog, handoff and finishing checks.** `Added` entries; the contract snapshots regenerated
  (`CICADA_UPDATE_CONTRACTS=true`; delete and record again an unreleased one the tool refuses). `docs-handoff.md` as
  the Breakage section says. `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`;
  `cargo test --workspace`; `bash scripts/ci/feature-builds.sh`; `openspec validate sandbox-server-tools --strict`.
  Commit.

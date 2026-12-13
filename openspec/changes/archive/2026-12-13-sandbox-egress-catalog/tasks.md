# Tasks

Normal lane. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (add to its
section; if 0.37.0 was released before this starts, raise the minor and `AGENTS_VERSION`). Follow `design.md`; the
spec is `specs/agent-spec`. Crate: `cicada-agents`; it uses `cicada_sandbox::door::EgressHost` (landed in
`sandbox-door-egress`) for the hosts' check.

- [x] 1. **The spec's profile.** Decision 1: `RunSpec.egress` with `egress.name` in the spec's own check. Verify: a
  spec with and without `egress` round-trips; a bad name is refused (`egress.name`).
- [x] 2. **The catalog's profiles.** Decision 2: `EgressProfile`, `EgressEntry` (with a schema), `CatalogConfig.egress`,
  the check through `EgressHost::check`, the LLM upstream's host refused on any port, `egress.unknown`,
  `ResolvedEgress` and `Resolved.egress`. Verify: "A known profile", "An unknown profile", "A bad profile" (no host, a
  bad host, the upstream's host on another port), the profile read from TOML.
- [x] 3. **The marks and the rule.** Decisions 3 to 5: `Mark`, `Marks` with `check`, `MountConfig.marks` and the
  profiles' defaults, `Resolved.marks`, the `trifecta` refusal after the limits and before `llm.*`. Verify: "Private
  data and a way out", "A mount marked public", "A profile is always a way out", "A profile that reaches private
  addresses", a `command` spec refused as a `claudeCode` one, `Resolved.marks` naming the parts, `Marks::check` alone,
  the default marks read from TOML.
- [x] 4. **The rules' list.** The list of rules on `Refusal` (rustdoc) with `egress.name`, `egress.unknown` and
  `trifecta` in their places. Verify: `cargo doc -p cicada-agents --no-deps` with `-D warnings`.
- [x] 5. **Changelog, handoff and finishing checks.** `Added` entries; the contract snapshots regenerated
  (`CICADA_UPDATE_CONTRACTS=true`; delete and record again an unreleased one the tool refuses). `docs-handoff.md` as
  the Breakage section says. `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`;
  `cargo test --workspace`; `bash scripts/ci/feature-builds.sh`; `openspec validate sandbox-egress-catalog --strict`.
  Commit.

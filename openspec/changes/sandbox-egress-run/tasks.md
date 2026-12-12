# Tasks

Normal lane. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (add to its
section; if 0.37.0 was released before this starts, raise the minor and `AGENTS_VERSION`). Follow `design.md`; the
specs are `specs/agent-run` and `specs/sandbox-runner`. Builds on `sandbox-door-egress` (the proxy, `EgressHost`),
`sandbox-egress-catalog` (`EgressEntry`, `Resolved.egress`) and `sandbox-door-usage` (`doorRead`), landed before this
starts.

- [x] 1. **The pinned Claude Code, recorded.** Decision 6, first, as the rest relies on it: `recording.md` in this
  change's folder, with what was run and seen, no raw system prompt or key. Verify: its calls to the door's host
  arrive in origin form with the four proxy variables set and `NO_PROXY` holding the host, and it reads
  `skipWebFetchPreflight`. If either fails, stop and report.
- [x] 2. **The rules and the door's hosts.** Decisions 1 and 2: `egress.harness` in `RunSpec::check` after
  `egress.name`; `egress.invalid` at the run's check step; `DoorRequest.egress` written into `/in/door.json`; the list
  of rules on `Refusal`. Verify: "A command run with a profile", "A host's policy gives a bad profile", "The door gets
  the hosts", a replay writes the same hosts.
- [x] 3. **The runner.** Decisions 3 and 4: the four proxy variables and `NO_PROXY` for every run with a door;
  `skipWebFetchPreflight` in every Claude Code run. Verify: "A run with a door", "A run without a door", "WebFetch's
  preflight".
- [ ] 4. **The end and E2E.** Decision 5: `DoorRead::Read.egress` and `RunEnd.egress`. Verify: "The end reports egress",
  an old journal without `egress`; the E2E of `design.md`'s Tests in `AgentRunDockerTest`, with `CICADA_E2E=1 cargo test
  -p cicada-e2e -- --nocapture` (or the class's filter) on this Mac's Docker. When the class's check of the door's usage
  fails, its message prints the door actor's state (phase, errors, pending end), as a `doorEnd` that ran out its 2
  minutes left no other trace (`sandbox-door-usage`'s code review 1).
- [ ] 5. **Changelog, handoff and finishing checks.** `Added` entries; the contract snapshots regenerated
  (`CICADA_UPDATE_CONTRACTS=true`; delete and record again an unreleased one the tool refuses). `docs-handoff.md` as
  the Breakage section says. `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`;
  `cargo test --workspace`; `bash scripts/ci/feature-builds.sh`; `openspec validate sandbox-egress-run --strict`; the
  E2E class `AgentRunDockerTest`. Commit.

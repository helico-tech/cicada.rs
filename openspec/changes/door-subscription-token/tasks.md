# Tasks

Normal lane, **BREAKING** only through the contract snapshots (design, Breakage). Version: the unreleased version
`python3 scripts/status.py`'s `release:` line names (0.39.0); add to its section and its upgrade note. Follow
`design.md`; the specs are in `specs/`. ADR 0107 is proposed; set it accepted, with this change's name and version.

- [x] 1. **The door's kind** (`cicada-sandbox`). Decisions 1 and 2: `DoorFile`'s `keyKind`, written only when
  `oauthToken` and refused without the LLM part; the headers and the beta. Verify: the scenarios of
  `specs/sandbox-door` before a fake upstream; `cargo test -p cicada-sandbox --all-features`.
- [x] 2. **The catalog's kind** (`cicada-agents`). Decisions 1 and 6: `LlmConfig`'s and `ResolvedLlm`'s `keyKind`,
  mapped in `door_files`; a `command` run's door file has none; the snapshots put back and recorded again. Verify: the
  scenarios of `specs/agent-spec`; `cargo test -p cicada-agents --all-features`.
- [x] 3. **Checked against the API** (decision 5), only when the change loop's prompt gives a token's path: one
  Haiku run through the door, with the key rules of `sandbox-real-run` applied to the token's file, the outcome in
  `recording.md`. Without a token: skip, and say so in `recording.md` and the handoff. Skipped: no token was given
  (`recording.md`).
- [x] 4. **Changelog, ADR, handoff and finishing checks.** Entries under the version's section and its upgrade note;
  ADR 0107 accepted; `docs-handoff.md` as the Breakage section says. `cargo fmt --all --check`; `cargo clippy
  --workspace --all-targets -- -D warnings`; `cargo test -p cicada-agents --all-features`; `cargo test -p
  cicada-sandbox --all-features`; `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents -p cicada-sandbox --no-deps`;
  `cargo test -p cicada-examples --test docs`; `openspec validate door-subscription-token --strict`. Commit.

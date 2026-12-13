# Tasks

Normal lane, **BREAKING** (design, Breakage). Version: 0.40.0; open `## 0.40.0 — unreleased` in CHANGELOG with its
summary and upgrade note, and raise the version places as the release guide lists. Follow `design.md`; the specs are
in `specs/`.

- [ ] 1. **The door's step** (`cicada-sandbox`). Decisions 1 to 3: `Price`'s `above` (`Step`), the cost by each
  answer's prompt, the cut answer, the check at start. Verify: the scenarios of `specs/sandbox-door`; `cargo test -p
  cicada-sandbox --all-features`.
- [ ] 2. **The catalog's step** (`cicada-agents`). Decisions 1, 3 and 5: `PriceStep`, `ModelPrices::above`, carried
  to the door's file; the rule in the rustdoc; `AGENTS_VERSION` 6 and the snapshots recorded again. Verify: the
  scenarios of `specs/agent-spec`; `cargo test -p cicada-agents --all-features`.
- [ ] 3. **The examples' prices.** Decision 4: `LlmConfig`'s rustdoc example (Opus 5.5's prices, Haiku's step, the
  cost of a cut) and the E2E's `llm_section`. Verify: the doctest; `cargo clippy -p cicada-e2e --all-targets`.
- [ ] 4. **Changelog, handoff and finishing checks.** The 0.40.0 section and upgrade note; `docs-handoff.md` as the
  Breakage section says. `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo
  test -p cicada-agents --all-features`; `cargo test -p cicada-sandbox --all-features`; `RUSTDOCFLAGS="-D warnings"
  cargo doc -p cicada-agents -p cicada-sandbox --no-deps`; `cargo test -p cicada-examples --doc`; E2E
  `CICADA_E2E=1 CICADA_E2E_ONLY=AgentRunDockerTest cargo test -p cicada-e2e -- --nocapture`; `openspec validate
  door-price-tiers --strict`. Commit.

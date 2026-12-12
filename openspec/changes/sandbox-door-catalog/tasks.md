# Tasks

Normal lane. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (0.37.0, started by
`sandbox-network`; add to its section). Follow `design.md`; the specs are `specs/agent-spec` and `specs/agent-run`.
`AGENTS_VERSION` rises once per release: if the unreleased version already raised it (`sandbox-network` does), leave
it, but regenerate the contract snapshots (`CICADA_UPDATE_CONTRACTS=true`).

- [ ] 1. **The door's rules outside its feature.** Decision 2: `decimal` and `upstream_base` of `cicada-sandbox` public
  and outside the `door` feature, with the `url` crate for the URL; `DoorFile::check` stays where it is. Verify:
  `cargo test -p cicada-sandbox --no-default-features --lib`, `bash scripts/ci/feature-builds.sh`, and that
  `cargo tree -p cicada-agents -e features` shows no `door` feature of `cicada-sandbox`.
- [ ] 2. **The catalog's LLM section.** Decisions 1, 2 and 7: `LlmConfig`, `ModelPrices`, `LlmBudget`, `DoorLimits`
  with their checks (the `DoorFile` the section gives run through the door's own check, the image as the agents',
  the secret-name and network-name rules, the limits' floors); amounts read by `decimal`, kept as micro-dollars,
  written as the micro-dollars divided by 1e6, their schemas `number`. The rustdoc example gives the documented
  catalog. Verify: the scenario "A bad LLM section" and each cause of the design's Tests, 7 places refused, and a
  proptest that every amount of 6 places up to $1,000 survives JSON exactly.
- [ ] 3. **`Resolved.llm` and the catalog's answer.** Decisions 3 and 4: `ResolvedLlm` (`#[non_exhaustive]`, every
  model's prices, `model` the main one) built by `ResolvedLlm::new(config, model)`, `LlmError`; the catalog gives it to
  a `claudeCode` spec only, refuses an unlisted model (`llm.model`), and fills in `defaultModel`;
  `AgentContainer::inputs` writes `Resolved.llm.model` into the run file, the spec's model without `llm`. Verify: "An
  unlisted model", "No model in the spec", "Exact amounts", and a `ResolvedLlm` with a model without a price refused.
- [ ] 4. **The run's check.** Decision 5: for a `command` spec it drops the policy's `llm` before it journals
  `Resolved`; for a `claudeCode` spec it refuses `llm.missing` and checks the section again (`llm.invalid`). The
  existing `claudeCode` test runs (as `the_container_is_a_hardened_child_with_the_runs_inputs` in
  `crates/cicada-agents/tests/run.rs`) get a catalog with an `llm` section. Verify, on virtual time with the fake
  runtime: "No LLM section", "A command spec with a section", "A run checked before the upgrade", "A host policy's
  bad section"; the contract test.
- [ ] 5. **`SecretStore`.** Decision 6: the trait, `Secret` (`Debug` as `Secret(..)`), `SecretError`, `FolderSecrets`
  with the name rule; the rustdoc says why `get` is synchronous and must not block for long. Verify: "A missing secret
  file", "A bad name", "A secret in a log", and a file read.
- [ ] 6. **Changelog, handoff and finishing checks.** `Added` entries under the unreleased version; a **Breaking** line
  that a `claudeCode` run without an LLM section is refused and a host's own policy sets `Resolved.llm` with
  `ResolvedLlm::new`. `docs-handoff.md` as the Breakage section says, with the documented catalog. `cargo fmt --all
  --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test --workspace`; `bash
  scripts/ci/feature-builds.sh`; `bash scripts/ci/dependency-trees.sh`; `openspec validate sandbox-door-catalog
  --strict`. Commit.

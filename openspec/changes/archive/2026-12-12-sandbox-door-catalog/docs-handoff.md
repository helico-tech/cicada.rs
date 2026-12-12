# Docs handoff for sandbox-door-catalog

Version: 0.37.0 (BREAKING). Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

The agents' catalog gains an optional LLM section: what a Claude Code run's door needs. It is checked when the catalog
is made, by the door's own rules, and carried to each `claudeCode` run in `Resolved.llm`. The real key will come from a
new `SecretStore`. Nothing starts a door yet (`sandbox-door-container` does), so Claude Code runs still cannot reach a
model; but a `claudeCode` run without an LLM section is now refused.

Public items:

- `cicada-agents`: `CatalogConfig.llm: Option<LlmConfig>`; `LlmConfig` (`image`, `upstream`, `keySecret`,
  `egressNetwork`, `models`, `defaultModel`, `betas`, `budget`, `doorLimits`) with `LlmConfig::new`; `ModelPrices`
  (`input`, `output`, `cacheWrite5m`, `cacheWrite1h`, `cacheRead`, `serverToolRequest`, `contextTokens`) with
  `ModelPrices::new`; `LlmBudget` (`default`) with `LlmBudget::new`; `DoorLimits` (`cpuMillis`, `memoryBytes`) with
  `DoorLimits::new` and its `Default`; `Resolved.llm: Option<ResolvedLlm>`; `ResolvedLlm` (`#[non_exhaustive]`: the
  door's `image` as a `ResolvedImage`, `upstream`, `keySecret`, `egressNetwork`, every model's prices in `models`,
  `betas`, `budget`, `doorLimits`, and `model`, the model the agent runs) with `ResolvedLlm::new(config, model)` and
  `ResolvedLlm::check`; `LlmError` (`message`); `SecretStore` (`get(name) -> Result<Option<Secret>, SecretError>`),
  `Secret` (`new`, `expose`, `Debug` as `Secret(..)`), `SecretError` (`Name`, `Read`), `FolderSecrets::new(folder)`.
  New refusal rules: `llm.model` (the catalog's), `llm.missing` and `llm.invalid` (the run's own).
- `cicada-sandbox`: `door::decimal`, `door::upstream_base`, `door::PRICE_PLACES` and `door::BUDGET_PLACES` are public
  and built without the feature `door`.

Proven by: `crates/cicada-agents/tests/llm.rs` (`a_section_loads_into_what_a_claude_code_run_gets`,
`an_unlisted_model_is_refused`, `a_catalog_without_a_section_gives_none`,
`a_bad_section_fails_the_catalog_with_the_cause`, `a_resolved_llm_refuses_a_model_without_a_price`,
`a_host_builds_a_section_in_rust`, and the proptest `every_amount_of_6_places_survives_the_journal`);
`crates/cicada-agents/tests/run.rs` (`a_claude_code_spec_without_an_llm_section_is_refused`,
`a_host_policys_bad_llm_section_is_refused_with_the_cause`, `an_unlisted_model_is_refused`,
`a_spec_without_a_model_runs_the_default_model`, `a_command_spec_gets_no_llm_section`,
`a_run_checked_before_the_upgrade_keeps_its_check`, and `the_container_is_a_hardened_child_with_the_runs_inputs`, whose
catalog now has a section); `crates/cicada-agents/tests/secret.rs`; the rustdoc examples of `LlmConfig` (the documented
catalog below), `Secret`, `FolderSecrets`, `door::decimal` and `door::upstream_base`. No guarantee row changes; no
doctest of the guides breaks (their `claudeCode` blocks only resolve a spec, which the catalog still does without a
section).

## 1. The LLM section, for the agents guide

**Where.** `docs/guide/agents.md`, `The run spec and its catalog` (a new paragraph or subsection after the catalog's
TOML), and the bold paragraph after the intro ("Command runs work end to end…").
**Text.**

- A catalog may hold an `llm` section: what each Claude Code run's door needs. Its fields: `image` (the door's own
  image, as an agent image's entry: a `reference` that is not empty, `pull`, an optional `runtime`; a spec cannot name
  it), `upstream` (the LLM's base URL, `https`, or `http` only to a loopback address; no user, query or fragment),
  `keySecret` (the name of the secret that holds the real key in the host's secret store: one or more of
  `A-Za-z0-9._-`, not `.` or `..`), `egressNetwork` (an existing Docker network of the operator's with a route out,
  which each door joins: a letter or digit, then `A-Za-z0-9_.-`), `models` (the price of each model a run may use, by
  its full model ID), `defaultModel` (one of `models`), `betas`, `budget` (`{default = <USD>}`, what each run may
  spend, above 0) and `doorLimits` (`cpuMillis` 500 and `memoryBytes` 256 MiB by default; at least 100 and 64 MiB).
- Amounts (prices and the budget) are USD numbers of at most 6 decimal places; more fail the catalog. In Rust they are
  whole micro-dollars (`ModelPrices.input` 5,000,000 for $5).
- `Catalog::new` checks the section as the door will check its `door.json`, so a catalog that loads gives doors that
  start; it does not check that the egress network exists, as the node does not reach Docker then.
- What a run gets: a `claudeCode` spec gets `Resolved.llm` with every model's prices (a subagent may ask for another
  model than the main one) and `model`, the spec's or the `defaultModel`; its run file names that model. A model the
  section does not price is refused with `llm.model`. A `command` spec gets no section.
- The documented catalog, from the rustdoc example of `LlmConfig` in `crates/cicada-agents/src/llm.rs` (a doctest of
  the crate):

  ```toml
  [llm]
  image = { reference = "registry.example.com/agents/door@sha256:9b1d0c3a" }
  upstream = "https://api.anthropic.com"
  keySecret = "anthropic-key"
  egressNetwork = "agents-egress"
  defaultModel = "claude-opus-5-5"
  betas = [
      "claude-code-20250219", "interleaved-thinking-2025-05-14", "context-management-2025-06-27",
      "per-turn-control-2026-07-01", "mid-conversation-tool-changes-2026-07-01",
      "thinking-token-count-2026-05-13", "effort-2025-11-24", "thinking-display-updates-2026-08-18",
      "advanced-tool-use-2025-11-20", "fallback-credit-2026-06-01",
  ]
  budget = { default = 20 }
  doorLimits = { cpuMillis = 500, memoryBytes = 268435456 }
  [llm.models.claude-opus-5-5]
  input = 5
  output = 25
  cacheWrite5m = 6.25
  cacheWrite1h = 10
  cacheRead = 0.5
  serverToolRequest = 0.01
  contextTokens = 1000000
  [llm.models.claude-haiku-5-5]
  input = 0.1
  output = 0.5
  cacheWrite5m = 0.125
  cacheWrite1h = 0.2
  cacheRead = 0.01
  serverToolRequest = 0.01
  contextTokens = 1000000
  ```

  The betas are the ten the pinned Claude Code sends
  (`openspec/changes/archive/2026-12-12-sandbox-door/recording.md`); the models are those it picks: the spec's or the
  default, and `claude-haiku-5-5` for a subagent.
- The intro's bold paragraph: still true that Claude Code runs cannot reach a model; add that a Claude Code run now
  needs the catalog's `llm` section, or it is refused (`llm.missing`).

**Caveats.**

- Give each model its highest price tier, long context included, so the door's count is not lower than the bill. The
  prices above are the list prices the recorded Claude Code reported (its `costUSD` per model); the builder did not
  check them against the published price list or a long-context tier: the docs session or the owner should, before
  the guide states them as the prices to use.
- Name models by their full IDs (`claude-opus-5-5`), never an alias such as `opus`: the door refuses an alias, and
  the catalog refuses a spec's alias with `llm.model`.
- Every request of the pinned Claude Code asks `max_tokens` 128,000. An answer cut short counts that as output and,
  when it saw no input counters, the model's whole context as 1-hour cache writes: about $13 a cut on
  `claude-opus-5-5` above. The budget must leave room for that.
- No server tools yet: a WebSearch of the agent is refused by the door (`sandbox-door-egress` adds them).

## 2. The run's LLM rules, for the agents guide

**Where.** `docs/guide/agents.md`, `Running a run` (the steps of the run), and wherever the guide lists refusal rules.
**Text.** In its saved `check` step, after the policy, whatever the policy: a `command` spec's LLM section is dropped,
unchecked, so its run gets no door; a `claudeCode` spec without one is refused with `llm.missing`, and one whose
section fails `ResolvedLlm::check` with `llm.invalid` and the cause. The rules: `llm.model` (the catalog's),
`llm.missing` and `llm.invalid` (the run's); the table is on `Refusal`'s rustdoc.
**Caveats.** A run whose check was saved before 0.37.0 keeps it: no section, not refused, and its run file names the
spec's model.

## 3. The secret store, for the agents guide

**Where.** `docs/guide/agents.md`, a short subsection under `Running a run` (or beside the catalog's LLM section).
**Text.** The real key never comes from the spec, the catalog or the agent: the catalog names the secret
(`keySecret`), and a `SecretStore` of the host gives it. `FolderSecrets::new("/run/secrets")` reads the file
`<folder>/<name>`, which fits Docker's secrets (`/run/secrets`) and a Kubernetes secret's volume; a missing file is
none, a name outside `A-Za-z0-9._-` (or `.`, `..`) is an error and reads nothing. A `Secret` prints as `Secret(..)`.
`get` is synchronous, as the container job reads the key when it writes a container's inputs: a host's own store must
not block for long (a file read, or a value it keeps fresh by itself and answers from memory). Example from the
rustdoc of `FolderSecrets` (a doctest of the crate).
**Caveats.** Nothing reads the store yet: `AgentRuns::with_secrets`, which hands it to the runs, comes with
`sandbox-door-container`. Do not document it as wired up.

## 4. Upgrade to 0.37.0

**Where.** `docs/how-to/upgrading.md`, `Upgrade to 0.37.0` (beside `sandbox-network`'s entries).
**Text.** A Claude Code run is refused without an LLM section (`llm.missing`). With the ready-made `Catalog`, add the
`llm` section. A host's own `RunPolicy` sets `Resolved.llm` for a `claudeCode` spec, built with
`ResolvedLlm::new(&llm_config, model)`, which checks it; the run checks it again (`llm.invalid`), and drops it for a
`command` spec. Claude Code runs could not reach the LLM before either (they had no network), so no working run
breaks. Runs checked before the upgrade keep their saved check. `AGENTS_VERSION` stays 3 (raised by
`sandbox-network` in this release), and the container's contract also changes with `Resolved`: the snapshots a host
records again for 0.37.0 (`CICADA_UPDATE_CONTRACTS=true`) hold both changes.
**Caveats.** None beyond the above.

## 5. The architecture row

**Where.** `docs/architecture.md`, the `cicada-agents` row.
**Text.** `Catalog`: add the LLM section (the door's image, upstream, key secret, egress network, priced models, the
default model, betas, budget and door limits), checked by the door's own rules when the catalog is made, carried to a
`claudeCode` run as `Resolved.llm` (`ResolvedLlm`); the run's check refuses a `claudeCode` spec without a good one and
drops a `command` spec's. `SecretStore` and `FolderSecrets`. Also fix the row's stale parts: the container is on its
run's network (not "no network"), and `AGENTS_VERSION` is 3 since 0.37.0.
**Caveats.** None.

## Blocking

None.

## Status

Built on `main` at `142c1e2b`; all of these passed there: `cargo fmt --all --check`,
`cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` with PostgreSQL (5,057 passed,
0 failed), `bash scripts/ci/feature-builds.sh`, `bash scripts/ci/dependency-trees.sh` and
`openspec validate sandbox-door-catalog --strict`.

Rebased on `main` at `ec3fc57e` (only `openspec/changes/` moved) for the notes of code review 1. These passed after the
rebase: `cargo fmt --all --check`; `cargo clippy -p cicada-sandbox -p cicada-agents --all-targets --all-features -- -D
warnings`; `cargo test -p cicada-sandbox -p cicada-agents --all-features` (286 passed, 0 failed); `cargo doc -p
cicada-agents -p cicada-sandbox --no-deps` with warnings denied; and `cargo test -p cicada-examples --test docs`.
What users see does not change, except that `door::decimal` now refuses NaN, infinity and negative values by name.
All the prose above is proposed text, and none of it is written yet.

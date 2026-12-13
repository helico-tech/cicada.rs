# Design

What a run needs to give its door (ADR 0097, part 7): the catalog's LLM section, carried to the run in `Resolved`, and
the secret store the key comes from. Nothing starts a door yet: `sandbox-door-container` does, with this. Split from
`sandbox-door-container` after its design review 2. Version: the next minor, after `sandbox-network`.

## Decisions

1. **The catalog's LLM section.** `CatalogConfig.llm: Option<LlmConfig>`, with public fields, serde: `image` (an
   `ImageConfig` of its own, so a spec cannot name the door's image as its agent; checked as `Catalog::new` checks the
   agents' images: a `reference` that is not empty, and a `runtime`, when set, by `check_runtime_name`; round 3, B1),
   `upstream`, `keySecret` (the secret's name: one or more of `[A-Za-z0-9._-]`, not `.` or `..`, the name rule of
   `FolderSecrets`, so a catalog that loads names a secret the shipped store can read; round 3, note 2), `egressNetwork`
   (an existing Docker network with a route out, the operator's: Docker's network-name rule,
   `[A-Za-z0-9][A-Za-z0-9_.-]*`, with an error that names the network; round 3, note 1), `models` (`BTreeMap<String,
   ModelPrices>`, keyed by full model IDs as the API names them, not aliases such as `opus`, which the door would
   refuse; each model's prices per million input, output, 5-minute and 1-hour cache-write and cache-read tokens, per
   server-tool request, and its `contextTokens`), `defaultModel` (a key of `models`), `betas`, `budget` (`LlmBudget`:
   `default`, USD, above 0; `sandbox-door-usage` adds an optional `max` with its reader; round 3, note 4), and
   `doorLimits` (`DoorLimits`: `cpuMillis` and `memoryBytes` of the door's container: 500 and 256 MiB by default, at
   least 100 and 64 MiB; round 2, note 3). No server tools: `sandbox-door-egress` adds them with their exit marks.
   Amounts are written as JSON numbers in USD, as in `door.json`, in the catalog and in `Resolved`'s journal (their
   schemas say `number`, `schemars(with = "f64")`; round 3, note 3), read exactly by the door's own `decimal` (at most 6
   places), and kept as whole micro-dollars (`u64`), so `CatalogConfig` and `Resolved` keep `Eq` (round 1, note 2); they
   are written as the micro-dollars divided by 1e6, never multiplied by 1e-6, which gives extra places that `decimal`
   refuses and a journal entry that does not decode (round 2, note 4).

2. **One check, the door's.** `ResolvedLlm::check` makes the `DoorFile` the section gives (a placeholder token) and runs
   the door's own check on it, its upstream URL rule included, and checks that `model` is one of the priced models and
   the limits' floors. `DoorFile::check` is already outside `cicada-sandbox`'s `door` feature; `upstream_base` and
   `decimal` move out too, with the `url` crate (already in the lock through `reqwest`) for the URL; `cicada-agents`
   keeps the default features off (round 1, note 1). `Catalog::new` runs it on the section with its `defaultModel`, so
   a catalog that loads gives doors that start. A missing egress network is not checked: the node does not reach
   Docker when the catalog loads.

3. **Carried in `Resolved`, built checked.** `Resolved.llm: Option<ResolvedLlm>` (`serde(default)`): the door's image,
   upstream, key secret, egress network, the prices of every model of the catalog's section (the door lets through only
   priced models, and Claude Code's subagent asks another model than the main one; the budget bounds them all; round 3,
   B2), betas, budget (the catalog's `default`; `sandbox-door-usage` adds a spec's own), door limits, and `model`.
   `ResolvedLlm` is `#[non_exhaustive]` and built by `ResolvedLlm::new(config: &LlmConfig, model: &str) ->
   Result<ResolvedLlm, LlmError>`, which runs the check and takes the image, the budget's `default` and every model's
   prices from the config, with `model` as the main model, so a host's own `RunPolicy` builds it from an `LlmConfig` as
   the catalog does (round 1, B2; round 2, note 3). The `check` step journals it as it journals `Resolved`, so a run
   keeps the section it started with. `sandbox-door-container` marks the runs it sets up (`Setup.door`), so a run saved
   by this change alone replays without a door step (round 2, note 1).

4. **The model the agent runs** (round 1, B1). `model` is the spec's, or the catalog's `defaultModel` when the spec
   names none; `AgentContainer::inputs` writes `Resolved.llm.model` into the run file, and the spec's model only for a
   request without `llm`. Without this a spec with no model would run Claude Code's own default, which the catalog may
   not price, and the door would refuse every request.

5. **Refusals, and `command` specs.** The catalog gives `llm` to a `claudeCode` spec only, and refuses its `model`
   that is not a key of `models` with `llm.model`; a catalog without `llm` answers such a spec without one, whatever
   its model, and the run refuses it with `llm.missing`. The run's `check` step, whatever the policy: for a `command`
   spec it drops any `llm` the policy answered before it journals `Resolved`, checks nothing of it, and so gives the
   run no door (round 2, B1); for a `claudeCode` spec it refuses a `Resolved` without `llm` with `llm.missing`, and runs
   `ResolvedLlm::check` again on what the policy answered (a host may deserialize one), refusing a bad one with
   `llm.invalid` and the cause (round 1, B2). The run decides these in its journaled `check` step, not in
   `Catalog::check`, so the agents guide's example of a catalog without `llm` still checks. A run checked before the
   upgrade replays its journaled check: no `llm`, no refusal, and its run file names the spec's model (round 2, note
   2).

6. **`SecretStore`.** `pub trait SecretStore: Send + Sync { fn get(&self, name: &str) -> Result<Option<Secret>,
   SecretError>; }`. Synchronous, unlike ADR 0097's sketch: the container job's `inputs`, where the door's key is read
   at create time, is a synchronous function; so `get` must not block for long: a file read, or a value a store over
   the network keeps fresh by itself (round 1, note 4); the rustdoc says so. `Secret` holds bytes and prints as
   `Secret(..)`. `FolderSecrets::new(path)` reads the file `<path>/<name>` (a name of `[A-Za-z0-9._-]`, not `.` or
   `..`), which fits Docker's and Kubernetes' secret folders. `AgentRuns::with_secrets`, which hands the store to the
   run, is `sandbox-door-container`'s, the change that reads it (round 2, note 5).

7. **The documented catalog** (the findings of `sandbox-door`'s reviews): the rustdoc example and the handoff give
   each model's highest price tier (long context included), the ten betas of
   `openspec/changes/archive/2026-12-12-sandbox-door/recording.md`, the models
   Claude Code picks, the subagent's `haiku` included, and say that every request asks `max_tokens` 128,000, which the
   budget's worst case uses.

## Tests

`Catalog::new`: an `llm` section loads into `ResolvedLlm`; no model, a `contextTokens` of 0, a budget of 0, a
`defaultModel` not in `models`, a bad upstream URL, an empty beta or limits under their floors fail with the cause;
amounts with 7 places fail; a `keySecret` outside the secret-name rule (as `anthropic/key`), an `egressNetwork` outside
Docker's rule, a door image with an empty `reference` or a `runtime` `check_runtime_name` refuses, fails; a
`ResolvedLlm` carries every model's prices, its `model` the main one; every amount of 6 places up to $1,000 survives
`Resolved`'s JSON exactly (a proptest). `ResolvedLlm::new` refuses a model without a price. Runs on the fake runtime: a
`claudeCode` spec without `llm` ends `refused` (`llm.missing`) from the run's check; a host policy's deserialized bad
`ResolvedLlm` ends `refused` (`llm.invalid`); an unlisted model is refused (`llm.model`); a spec without a model gets
`defaultModel`, and its run file names it; a `command` spec under a catalog with `llm`, or under a host policy that
answers a bad `llm`, runs with none and is not refused; a journal checked before the upgrade replays without `llm` and
its run file names the spec's model. `FolderSecrets`: a file read, a missing one `None`, a bad name an error; `Secret`'s
`Debug` shows no bytes.

## Breakage

- New public items: `SecretStore`, `Secret`, `SecretError`, `FolderSecrets`, `CatalogConfig.llm`, `LlmConfig`,
  `ModelPrices`, `LlmBudget`, `DoorLimits`, `Resolved.llm`, `ResolvedLlm` and `LlmError`; `cicada-sandbox`'s
  `decimal` and `upstream_base` outside the `door` feature. A `claudeCode` run without an LLM is refused, and a host's
  own policy must now set `Resolved.llm` for one; it could not reach the LLM before either (no network).
  `AGENTS_VERSION` rises, as the flow's check and `Resolved` change; the contract snapshots are regenerated.
- Handoff: the LLM section, the refusals and the secret store for the agents guide; the upgrade guide (`AGENTS_VERSION`
  rises; a host's own policy sets `Resolved.llm` for a `claudeCode` spec with `ResolvedLlm::new`); the `cicada-agents`
  row of `docs/architecture.md`.

## Design review

Round 1 (`sandbox-door-catalog.design.1`, not yet): B1 the run file names `Resolved.llm.model`; B2 `ResolvedLlm::new`
checks, and the run checks again (`llm.invalid`) whatever the policy; B3 the secret store's requirement. Notes taken:
`decimal` and `upstream_base` outside the feature, amounts as USD numbers in JSON, the door's image inline, limits'
floors, why `get` is synchronous, `llm.missing` in the agent-run spec, an out-of-scope list, the architecture row.

Round 2 (`sandbox-door-catalog.design.2`, not yet): B1 a `command` spec's `llm` is dropped by the run's check, not
checked, and gives no door; a catalog without `llm` leads to `llm.missing` whatever the model. Notes taken: runs saved
by this change alone replay without a door (`Setup.door` in `sandbox-door-container`); the upgrade's scenario and guide;
the types named, `ResolvedLlm::new(config, model)`, the image's name and empty names checked; micro-dollars divided by
1e6; `with_secrets` moved to `sandbox-door-container`; the untestable "without blocking for long" left to the rustdoc.

Round 3 (`sandbox-door-catalog.design.3`, not yet): B1 the door image checked as the agents' (`reference` not empty,
`runtime` by `check_runtime_name`); B2 `ResolvedLlm` carries every model's prices, `model` only the main one. Notes
taken: Docker's network-name rule for `egressNetwork`, the secret-name rule for `keySecret`, the amounts' schemas and
the existing `claudeCode` test's catalog (tasks), `max` left to `sandbox-door-usage`, the recording's path and full
model IDs. No round 4: each fix is a line.

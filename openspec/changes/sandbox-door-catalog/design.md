# Design

What a run needs to give its door (ADR 0097, part 7): the catalog's LLM section, carried to the run in `Resolved`, and
the secret store the key comes from. Nothing starts a door yet: `sandbox-door-container` does, with this. Split from
`sandbox-door-container` after its design review 2. Version: the next minor, after `sandbox-network`.

## Decisions

1. **The catalog's LLM section.** `CatalogConfig.llm`, optional: `image` (a key of `images`), `upstream`,
   `keySecret` (the secret's name), `egressNetwork` (an existing Docker network with a route out, the operator's),
   `models` (each model's prices per million input, output, 5-minute and 1-hour cache-write and cache-read tokens, per
   server-tool request, and its `contextTokens`), `defaultModel` (a key of `models`), `betas`, `budget` (`default`
   and `max`, USD), and `doorLimits` (`cpuMillis` and `memoryBytes` of the door's container, 500 and 256 MiB by
   default). No server tools: `sandbox-door-egress` adds them with their exit marks. Amounts are exact decimals of at
   most 6 places, kept as whole micro-dollars (`u64`), so `CatalogConfig` and `Resolved` keep `Eq`.

2. **Checked as the door checks it.** `Catalog::new` makes the `DoorFile` the section gives (a placeholder token) and
   runs the door's own check on it, its upstream URL rule included, so a catalog that loads gives doors that start.
   `DoorFile`'s check and `upstream_base` move out from behind `cicada-sandbox`'s `door` feature, as `DoorFile` is
   always built (round 2, note 5); `cicada-agents` keeps the default features off. A missing egress network is not
   checked here: the node does not reach Docker when the catalog loads.

3. **Carried in `Resolved`.** `Resolved.llm: Option<ResolvedLlm>` (`serde(default)`): the door's image, upstream, key
   secret, egress network, prices, betas, budget (the catalog's `default`; `sandbox-door-usage` adds a spec's own),
   door limits, and `model`, the one the run file names: the spec's, or the catalog's `defaultModel` (round 2, note
   3). The `check` step journals it as it journals `Resolved`, so a run keeps the section it started with.

4. **Refusals, in the run's `check` step** (round 2, note 2). A `claudeCode` spec whose `Resolved` has no `llm` is
   refused with the rule `llm.missing`, whatever the policy, as the run decides it in its journaled `check` step, not
   in `Catalog::check`: the agents guide's example of a catalog without `llm` still checks. The catalog refuses a
   `model` that is not a key of `models` with `llm.model`. A `command` spec ignores the section.

5. **`SecretStore`.** `pub trait SecretStore: Send + Sync { fn get(&self, name: &str) -> Result<Option<Secret>,
   SecretError>; }`, synchronous, as it is read outside an await; `Secret` holds bytes and prints as `Secret(..)`.
   `FolderSecrets::new(path)` reads the file `<path>/<name>` (a name of `[A-Za-z0-9._-]`, not `.` or `..`).
   `AgentRuns::with_secrets(store)`; nothing reads it until `sandbox-door-container`.

6. **The documented catalog** (the findings of `sandbox-door`'s reviews): the rustdoc example and the handoff give
   each model's highest price tier (long context included), the ten betas of `sandbox-door/recording.md`, the models
   Claude Code picks, the subagent's `haiku` included, and say that every request asks `max_tokens` 128,000, which the
   budget's worst case uses.

## Tests

`Catalog::new`: an `llm` section loads into `ResolvedLlm`; no model, a `contextTokens` of 0, a `default` above `max`, an
unknown image, a `defaultModel` not in `models`, a bad upstream URL or an empty beta fail with the cause; amounts with 7
places fail. Runs on the fake runtime: a `claudeCode` spec without `llm` ends `refused` (`llm.missing`) from the run's
check; an unlisted model is refused (`llm.model`); a spec without a model gets `defaultModel` in `ResolvedLlm`; a
`command` spec under a catalog with `llm` has none. `FolderSecrets`: a file read, a missing one `None`, a bad name an
error; `Secret`'s `Debug` shows no bytes.

## Breakage

- New public items: `SecretStore`, `Secret`, `SecretError`, `FolderSecrets`, `AgentRuns::with_secrets`, the catalog's
  `llm`, `Resolved.llm` and `ResolvedLlm`; a host that builds `Resolved` with a literal adds the field. A `claudeCode`
  run without an LLM is refused; it could not reach the LLM before either (no network). `AGENTS_VERSION` rises, as the
  flow's check and `Resolved` change; the contract snapshots are regenerated.
- Handoff: the LLM section, the refusals and the secret store for the agents guide.

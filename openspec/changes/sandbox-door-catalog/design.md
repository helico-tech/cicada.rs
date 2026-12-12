# Design

What a run needs to give its door (ADR 0097, part 7): the catalog's LLM section, carried to the run in `Resolved`, and
the secret store the key comes from. Nothing starts a door yet: `sandbox-door-container` does, with this. Split from
`sandbox-door-container` after its design review 2. Version: the next minor, after `sandbox-network`.

## Decisions

1. **The catalog's LLM section.** `CatalogConfig.llm`, optional: `image` (an image entry of its own, the shape of an
   `images` entry, so a spec cannot name the door's image as its agent; round 1, note 3), `upstream`, `keySecret` (the
   secret's name), `egressNetwork` (an existing Docker network with a route out, the operator's), `models` (each
   model's prices per million input, output, 5-minute and 1-hour cache-write and cache-read tokens, per server-tool
   request, and its `contextTokens`), `defaultModel` (a key of `models`), `betas`, `budget` (`default` and `max`, USD),
   and `doorLimits` (`cpuMillis` and `memoryBytes` of the door's container: 500 and 256 MiB by default, at least 100
   and 64 MiB). No server tools: `sandbox-door-egress` adds them with their exit marks. Amounts are written as JSON
   numbers in USD, as in `door.json`, in the catalog and in `Resolved`'s journal, read exactly by the door's own
   `decimal` (at most 6 places), and kept as whole micro-dollars (`u64`), so `CatalogConfig` and `Resolved` keep `Eq`
   (round 1, note 2).

2. **One check, the door's.** `ResolvedLlm::check` makes the `DoorFile` the section gives (a placeholder token) and runs
   the door's own check on it, its upstream URL rule included, and checks that `model` is one of the priced models and
   the limits' floors. `DoorFile::check` is already outside `cicada-sandbox`'s `door` feature; `upstream_base` and
   `decimal` move out too, with the `url` crate (already in the lock through `reqwest`) for the URL; `cicada-agents`
   keeps the default features off (round 1, note 1). `Catalog::new` runs it on the section with its `defaultModel`, so
   a catalog that loads gives doors that start. A missing egress network is not checked: the node does not reach
   Docker when the catalog loads.

3. **Carried in `Resolved`, built checked.** `Resolved.llm: Option<ResolvedLlm>` (`serde(default)`): the door's image,
   upstream, key secret, egress network, prices, betas, budget (the catalog's `default`; `sandbox-door-usage` adds a
   spec's own), door limits, and `model`. `ResolvedLlm` is `#[non_exhaustive]` and built by `ResolvedLlm::new(…) ->
   Result<_, LlmError>`, which runs the check, so a host's own `RunPolicy` builds it the same way (round 1, B2). The
   `check` step journals it as it journals `Resolved`, so a run keeps the section it started with.

4. **The model the agent runs** (round 1, B1). `model` is the spec's, or the catalog's `defaultModel` when the spec
   names none; `AgentContainer::inputs` writes `Resolved.llm.model` into the run file, and the spec's model only for a
   request without `llm`. Without this a spec with no model would run Claude Code's own default, which the catalog may
   not price, and the door would refuse every request.

5. **Refusals.** The catalog refuses a spec's `model` that is not a key of `models` with `llm.model`. The run's `check`
   step, whatever the policy, refuses a `claudeCode` spec whose `Resolved` has no `llm` with `llm.missing`, and runs
   `ResolvedLlm::check` again on what the policy answered (a host may deserialize one), refusing a bad one with
   `llm.invalid` and the cause (round 1, B2). The run decides these in its journaled `check` step, not in
   `Catalog::check`, so the agents guide's example of a catalog without `llm` still checks. A `command` spec ignores
   the section.

6. **`SecretStore`.** `pub trait SecretStore: Send + Sync { fn get(&self, name: &str) -> Result<Option<Secret>,
   SecretError>; }`. Synchronous, unlike ADR 0097's sketch: the container job's `inputs`, where the door's key is read
   at create time, is a synchronous function; so `get` must not block for long: a file read, or a value a store over
   the network keeps fresh by itself (round 1, note 4). `Secret` holds bytes and prints as `Secret(..)`.
   `FolderSecrets::new(path)` reads the file `<path>/<name>` (a name of `[A-Za-z0-9._-]`, not `.` or `..`), which fits
   Docker's and Kubernetes' secret folders. `AgentRuns::with_secrets(store)`; nothing reads it until
   `sandbox-door-container`.

7. **The documented catalog** (the findings of `sandbox-door`'s reviews): the rustdoc example and the handoff give
   each model's highest price tier (long context included), the ten betas of `sandbox-door/recording.md`, the models
   Claude Code picks, the subagent's `haiku` included, and say that every request asks `max_tokens` 128,000, which the
   budget's worst case uses.

## Tests

`Catalog::new`: an `llm` section loads into `ResolvedLlm`; no model, a `contextTokens` of 0, a `default` above `max`,
a `defaultModel` not in `models`, a bad upstream URL, an empty beta or limits under their floors fail with the cause;
amounts with 7 places fail; the amounts survive `Resolved`'s JSON exactly. `ResolvedLlm::new` refuses a model without a
price. Runs on the fake runtime: a `claudeCode` spec without `llm` ends `refused` (`llm.missing`) from the run's check;
a host policy's deserialized bad `ResolvedLlm` ends `refused` (`llm.invalid`); an unlisted model is refused
(`llm.model`); a spec without a model gets `defaultModel`, and its run file names it; a `command` spec under a catalog
with `llm` has none. `FolderSecrets`: a file read, a missing one `None`, a bad name an error; `Secret`'s `Debug` shows no
bytes.

## Breakage

- New public items: `SecretStore`, `Secret`, `SecretError`, `FolderSecrets`, `AgentRuns::with_secrets`, the catalog's
  `llm`, `Resolved.llm`, `ResolvedLlm` and `LlmError`; `cicada-sandbox`'s `decimal` and `upstream_base` outside the
  `door` feature. A `claudeCode`
  run without an LLM is refused; it could not reach the LLM before either (no network). `AGENTS_VERSION` rises, as the
  flow's check and `Resolved` change; the contract snapshots are regenerated.
- Handoff: the LLM section, the refusals and the secret store for the agents guide; the `cicada-agents` row of
  `docs/architecture.md`.

## Design review

Round 1 (`sandbox-door-catalog.design.1`, not yet): B1 the run file names `Resolved.llm.model`; B2 `ResolvedLlm::new`
checks, and the run checks again (`llm.invalid`) whatever the policy; B3 the secret store's requirement. Notes taken:
`decimal` and `upstream_base` outside the feature, amounts as USD numbers in JSON, the door's image inline, limits'
floors, why `get` is synchronous, `llm.missing` in the agent-run spec, an out-of-scope list, the architecture row.

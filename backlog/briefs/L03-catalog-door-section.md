# L03 — The agent catalog gets a `door` section

Source: the open proposal `catalog-door-section` of the old task list (reported by a host on 0.40.1).

## Problem

A `command` run with an egress profile gets a door without the LLM. That door takes its image, its egress network
and its limits from the catalog's LLM section (`Catalog`'s resolve, `crates/cicada-agents/src/catalog.rs`). So a
catalog that hosts only command runs must carry an `llm` section, with an upstream, a key secret's name, a default
model with prices and a budget, though no run uses an LLM.

1. The catalog states an LLM it never uses, and a reader takes it for one.
2. A `claudeCode` spec sent to that run type is not refused `llm.missing`, as a catalog without an LLM would refuse
   it. It is refused `image.unknown` or ends `notStarted`, depending on the host.

## Change

- A catalog section `door` of its own: the door's `image`, `egressNetwork` and `limits` (today `llm.image`,
  `llm.egressNetwork`, `llm.doorLimits`). A `command` run with a profile needs `door`, not `llm`; without `door` it
  is refused `egress.door`.
- `llm` keeps what is the LLM's own: `upstream`, `keySecret`, `keyKind`, `models`, `defaultModel`, `betas`,
  `budget`, `serverTools`. A `claudeCode` spec needs both sections; a catalog without `llm` refuses it
  `llm.missing`.
- **Move, do not add** (decided from the owner's direction: breaking changes are allowed, and one place per setting
  is simpler than two with a rule for which wins). It is **BREAKING** for every host's catalog: one edit, described
  in the upgrade guide.
- Change only the catalog's shape. Split the resolved policy (`ResolvedLlm`) too only if the code is clearly
  simpler for it; that changes the contracts in `crates/cicada-agents/tests/contracts` and raises `AGENTS_VERSION`.

## Done when

- [x] A test: a catalog with `door` and without `llm` runs a `command` spec with a profile, and refuses a
      `claudeCode` spec with `llm.missing`.
- [x] A test: a catalog with the three keys still under `llm` is refused at load with a message that says where
      they moved.
- [x] The catalog of the E2E node (`AgentRunDockerTest`) is updated and that class passes.
- [x] `docs/guide/agents.md` and `docs/how-to/upgrading.md` describe the section and the move.

## Check

```sh
cargo test -p cicada-agents --all-features
CICADA_E2E=1 CICADA_E2E_ONLY=AgentRunDockerTest cargo test -p cicada-e2e -- --nocapture
```

## Out of scope

Other changes to the catalog.

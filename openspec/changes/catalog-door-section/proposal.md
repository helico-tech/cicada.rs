# Proposal

## Why

A `command` run with an egress profile gets a door without the LLM (`sandbox-door-command`, 0.39.0). That door takes
its image, its egress network and its limits from the catalog's LLM section (`Catalog`'s resolve, `catalog.rs`: "a
command run with a profile gets a door without the LLM, which takes its settings from the section"). So a catalog that
hosts only command runs must still carry an `llm` section, with an upstream, a key secret's name, a default model with
prices and a budget, though no run of it uses an LLM (Factory, 2026-12-13, on `runs.command-run` with v0.40.1):

1. The catalog states an LLM it never uses, and a reader takes it for one.
2. A `claudeCode` spec sent to that run type is not refused `llm.missing`, as a catalog without an LLM would refuse
   it. Depending on the host's images and secrets, it is refused `image.unknown`, or it ends `notStarted` (`door`).

Factory hosts its command runs without a secret store, so no credential reaches that door; the gap is clarity and the
refusal, not a leak. Not blocking: Factory ships with the `llm` section and a comment that says why.

## What Changes

- A catalog section `door` of its own: the door's `image`, `egressNetwork` and `limits` (today `llm.image`,
  `llm.egressNetwork`, `llm.doorLimits`). A `command` run with a profile needs `door`, not `llm`; without `door` it is
  refused `egress.door`, as without `llm` today.
- `llm` keeps what is the LLM's own: `upstream`, `keySecret`, `keyKind`, `models`, `defaultModel`, `betas`, `budget`,
  `serverTools`. A `claudeCode` spec needs both sections; a catalog without `llm` refuses it `llm.missing`.

## To decide

- Move or add. Moving the three keys is **BREAKING** for every host's catalog (one edit, in an upgrade section), and
  leaves one place for each setting. Adding `door` beside them keeps old catalogs working, but gives two places for
  the same setting, and rules for which wins.
- Whether the resolved policy splits too (`ResolvedLlm` carries the door's settings into the run's saved check and
  the door's request), which changes the contracts in `crates/cicada-agents/tests/contracts` and raises
  `AGENTS_VERSION`; or only the catalog's shape changes.

## Order

After `synchronize-mcp-capacity-test`, before `validation-after-type-replacement`.

## Impact

Crates: cicada-agents, cicada-e2e (the catalog's sections and their checks; the E2E node's catalog in
`AgentRunDockerTest`).

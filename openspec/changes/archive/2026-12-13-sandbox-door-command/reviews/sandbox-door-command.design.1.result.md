Verdict: not yet

## Blocking

1. A command run's door settings have no source: the code contradicts decision 2. The catalog gives its LLM section to `claudeCode` specs only (`catalog.rs` 453-474), and `Checked::llm` (`run.rs`) drops a `command` spec's section, so the ready-made catalog refuses every command spec with a profile (`egress.door`). `DoorRequest.llm` is required, and `door_files` (also run by `secret`) always reads `llm.key_secret`. Do: the catalog answers its section (default model and budget) for a command spec with a profile; the run keeps and checks it (`llm.invalid`, `egress.invalid`); one new `DoorRequest` field marks "no LLM part", so `door_files` writes none and reads no key. Say what a host's own policy must answer.
2. The deltas leave contradicting requirements. agent-run: "A Claude Code run needs a good LLM" (scenario "A command spec with a section"), "A Claude Code run starts its door first", "A run's end names its door's outputs" (scenario "A run without a door"), "The agent types' version is 4". sandbox-door: "The door starts and stops cleanly" (key read), scenario "A bad budget". Add MODIFIED deltas.

## Notes

1. Decision 4: the proxy's refusals by rule (`egressPlainHttp`, `egressToken`, `egressBusy`) live only in `llm.refusals`. Simpler: keep `llm`, as `with_door_counts` already does.
2. Breakage misses `cicada-sandbox`'s API: `DoorFile`'s public fields change type.
3. Handoff misses `docs/architecture.md` (both agent rows say Claude Code only; "4 since 0.38.0") and agents guide line 187.
4. Upgrade note: with an old door image, a command run fails `door` after the runner's 5-minute ready wait.
5. Decision 3's last sentence is stale. Place `egress.door` in the rule table.

## Question for the owner

- Does Factory's catalog have an LLM section? With only a subscription (gap 2), it must write a full one to get a proxy.

## Not checked

Builds, tests, Factory's real catalog.

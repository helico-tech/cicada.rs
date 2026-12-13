Verdict: not yet

## Blocking

B1. design 3/6: how the LLM section reaches the run. `AgentRun` holds only `Arc<dyn RunPolicy>`, so the section (and default CPU/memory) must come through `Resolved`, journalled at `check`. Say so, and what a `claudeCode` run does when a host's own policy omits it. f64 prices drop `Eq` from `Resolved`/`CatalogConfig`, an unnamed break.

B2. design 7, scenario "A missing secret": the container actor answers only at its end, so a run sending both starts cannot promise "no agent is created". Decide what the `door` step waits for (the secret checked in the flow?), what a door end during the agent does, and wait for the door's end before answering, `noEnd` and cancel included.

B3. design 6: the door's actor key. Container name = prefix + key; with one prefix and the run's id, the door's create adopts the agent's container. Name the key (`<id>-door`?) and how the archiver and an agent-type `OrphanWatch` see it.

B4. Tests: the E2E contradicts decision 4. `claude --version` is a `command` run (no door); a real `claudeCode` run without a key exits at once. Decide what keeps it alive and how a probe joins its network.

## Notes

1. `Catalog::new` should call `DoorFile::check` and the upstream rule, or a passing catalog makes every door exit 2.
2. Missing egress network: Docker's 404 maps to `Other`, retried until `runtimeErrors`; add a scenario. The door's `timeout` must not be the settings'; `stop_grace` under 5 s cuts its last write.
3. Rules `llm`/`model` break the dotted names; a spec without `model` is undecided.
4. tokio's `bind` already resolves names; on IPv6-enabled networks `door` gives two addresses: every door exits 2.
5. agent-run's "run one container" (sandbox-network) needs a MODIFIED delta.

## Questions for the owner

None.

## Not checked

Docker DNS and 404 live; no build.

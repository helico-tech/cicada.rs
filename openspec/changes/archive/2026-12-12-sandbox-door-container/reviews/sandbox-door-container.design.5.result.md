Verdict: not yet

## Blocking

B1. design.md decision 2 and the spec's "A door that ends by itself": the shape of a `failed` (`door`) `RunEnd` is open. `RunEnd` has one `code`, `kind` and `logTail`, each "the container's". The natural reading mixes the agent's code and log with the door's message, but the door's cause (an exit 2 for bad input) is only in its log. I would take `code`, `kind`, `message` and `logTail` from the door, keep the agent's `outputs`, `session`, `usage`, `model`, `lastSeq` and `changes`, and say so in the scenario.

## Notes

1. Simpler: put `secret` before the pools, right after `check`. No give-back path, and a missing secret fails before any permit wait.
2. "Created and started before the agent's" (spec, Tests) is not guaranteed: two actors, and the run does not wait. Test the journal's order instead.
3. Name `DoorContainer`'s `MAX_TURN` (a pull, a 10 s stop) and whether `door()` has the store: where a failed door's log goes.
4. Decision 1, a missing egress network: the run sees it only if the door's errors run out first (about 6 minutes by default). An earlier `Stop` ends the door `stopped` and hides the cause. Reword it, or leave it to `sandbox-door-llm`.
5. Wording: it is `containers()`, not `container()`. `Remove` stops with `stop_grace`; it does not kill. "Logs it" outside a step logs again on each replay. Handoff: without `runs.door()`, each run waits 2 minutes; the operator's door image needs `/out` writable by uid 10001; `AGENTS.md`'s `cicada-agents` row.

## Questions

None.

## Not checked

No build or tests; a scratch check compiled the const join under `forbid(unsafe_code)`. Not checked: Docker with two networks at create, network removal beside an exited container, `TestActors`' order of two children's first turns, and the unbuilt changes before this one.

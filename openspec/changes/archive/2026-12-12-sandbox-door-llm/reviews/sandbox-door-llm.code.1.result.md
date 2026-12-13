Verdict: fix needed

## Blocking

1. `openspec/changes/sandbox-door-llm/docs-handoff.md` misses one place and gets one case wrong.
   a. `docs/guide/agents.md:14-16` says "Claude Code runs cannot reach a model yet". This change makes that false,
      as the new CHANGELOG summary says. No item tells the docs session to rewrite it, and item 1's new paragraph
      would contradict it. Fixed: an item for that paragraph, saying what works now and what is still missing (usage
      in the run's end, server tools, no run against the real API yet).
   b. Item 2 and the Behaviour bullet say a door that never gets ready ends the run `failed` (`runnerFailed`), with
      the door's log tail to look at. But `RunEnd::with_door` (`crates/cicada-agents/src/end.rs:258`) ends it
      `failed` (`door`), with the door's log tail, when the door ended by itself. The end is `runnerFailed` only when
      the door was stopped while still starting or out of reach. Then the end has no door log tail, and the door's
      container is removed with the run. Fixed: both texts name both ends and what each holds.

## Notes

1. New lines over 120 columns: `crates/cicada-agents/src/container.rs:129`, `crates/cicada-agents/src/run.rs:460`,
   `crates/cicada-sandbox/src/runner.rs:11`, `e2e/README.md:70`.
2. No test covers `prepare` at the time-out (the stderr line, `Failure::Runner`, exit 6). Only `wait_ready`
   returning `false` is tested, as the design planned.
3. `proposal.md`'s Decided section still says `ANTHROPIC_AUTH_TOKEN`; fix it when archiving.
4. Handoff item 4: the closing sentence also says "no transcript store yet", so remove only its door part.

Code, tasks, specs, version 0.37.0, changelog and contract snapshot look right; `env_remove` lets a set variable win.

## Not checked

I ran no build, test or E2E; I relied on the builder's report. I did not check the pinned Claude Code with
`ANTHROPIC_API_KEY` against the real API (R1).

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

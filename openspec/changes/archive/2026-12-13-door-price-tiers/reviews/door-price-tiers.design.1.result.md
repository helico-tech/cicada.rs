Verdict: not yet

## Blocking

1. **A cut answer's input: "input" vs the code.** design.md decision 2 and sandbox-door's scenario "A cut answer that saw no input" count `contextTokens` "as input". `Counters::cut` (count.rs:87) and the current scenario "A connection reset after the request went out" count them as 1-hour cache writes, the highest input rate. Taken word for word, a builder would lower the worst case: on Haiku's step, input is $0.50 and a 1-hour write is $1. Fix: "as 1-hour cache-write tokens at the step's prices".

2. **Where the step is checked.** agent-spec says the catalog is checked "by the door's own check of the `door.json` it gives" (`ResolvedLlm::check` → `DoorFile::check`). Decision 3 says only "the catalog checks a step", and the sandbox-door delta adds no refusal. If only `LlmConfig` checks it, a host policy's `ResolvedLlm` and the door both accept a bad step, and the door never checks the step's decimals (`Rates::of` fails at start instead). Fix: put the whole step check in `check_llm` (decimals, `tokens` above 0 and below `contextTokens`, no lower price). Modify "A bad config" so the door exits 2 on a bad step.

## Notes

- Name the other text that has to change: llm.rs's "about $13" a cut on Opus becomes about $10.56 (the guide already says $10.56), and `Price`'s rustdoc (door/mod.rs:207) has the "highest price tier" rule too.
- Name the public API: the step's type, and how a host sets it on `ModelPrices` (`#[non_exhaustive]`, made by `new` with 7 arguments), for example a setter. Also `serde(default)` on the step, so runs saved before 0.40.0 still read.
- Decision 5's reason is wrong: `ModelPrices` is `deny_unknown_fields`, so an older node refuses `above`; it does not drop it. The version bump is still right.
- `iterations` are summed (count.rs:28), so such an answer's prompt is their sum. That only ever counts high. Say so.
- The proposal's third Why item says the suite is "worth a line", but Decided says it "stays a note". Say whether the change writes that line or nothing.

## Questions for the owner

None.

## Not checked

The prices (taken as given), how Anthropic bills `iterations` past the size, the contract snapshots. I built nothing and ran no tests or Docker.

Verdict: not yet

## Blocking

1. **A panicking observer's span has no rule.** Where: `specs/turn-observer/spec.md`, and design decision 2. Why: the existing requirement "An observer has no say in a turn" says a panic in `turn_started` changes nothing and that observer's headers are dropped. `Observers::start` (`observer.rs`) gives each observer its own `TurnStart` and merges only when the call returns, so a span set before a panic can be kept or dropped. Both are easy to build, and nothing says which. Fix: one sentence plus a scenario. "A panicking `turn_started` sets no span. An earlier observer's span stays." Test it next to the existing panic scenario.

## Notes

- The design should say how long the span lives. If `Observed` keeps it until the commit, the span closes after the commit, so span-duration layers (tracing-opentelemetry) time the commit too. Move the span into the handler's future, so it closes when the handler ends or times out.
- Decision 2's reason is wrong: fmt subscribers print the whole span chain. The real reason is that a span built in `turn_started` has no parent, so spans from several observers cannot be nested. The rule itself is fine.
- `tracing-subscriber` is a workspace dependency, but not a dev-dependency of `cicada`. The tests must add it, or record with a small `Subscriber` of their own. Use `set_default` on the paused current-thread runtime.
- Docs handoff: a span that the filter turns off (`info_span!` under `RUST_LOG=warn`) drops `work_id` from every line, even the warnings. The guide should say to pick the span's level with that in mind. The rustdoc should say a span set in a claim-limit start is not used, because no handler runs.
- The proposal's What Changes still reads as if the node builds the span from a list of headers. Align it with decision 1, or leave it to the archived history.

## Questions for the owner

None.

## Not checked

I built and ran nothing. I did not read the full worker test harness, and I did not check that `tracing` scoped dispatch works across its spawned tasks.

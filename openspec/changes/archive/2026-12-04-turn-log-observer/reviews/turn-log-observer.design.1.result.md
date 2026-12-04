Verdict: not yet

Blocking

1. `register::<A>()` error paths are open (design.md D5, specs/test-support). `build` returns `Result<_, StartError>`, and a hosted type that does not build is a `StartError`. A registered one panics instead: two ways to fail for one fault. Two cases have no answer and no scenario: `register_contract` answering `Conflict` (same name, other schemas) and `InvalidContract`. It is also unclear whether "at the start" means before or after `initialize`. My pick: register before `initialize`, and turn every failure into a `StartError` that names the type. Add a scenario.
2. The `sent` line's fields can be read two ways (D2). Every line has `actor`, `msg` and `id`, and `sent` adds `to`, `msg` and `id`: are those the turn's or the sent message's? The tests check "the fields above". Give the sent message's fields their own names.

Notes

- Sends are visible only in `TurnEnd::sent()`, after the commit. So the `sent` lines come at the end, and a turn without a commit logs none. Say so.
- Not settled: the clock behind `took` (tokio `Instant` keeps tests on virtual time) and the value of `retry`. The spec has no retried or cancelled scenario.
- The drop warning fires for each turn in flight at every graceful stop. The executor already logs that at `info`. The reasons it lists also leave out "commit could not get through", which observer.rs has.
- Only the last span set is kept, so `TurnLog` and a host's span observer (`WorkSpan` in the docs) replace each other. The handoff should say which order to add them in.
- Two behaviours under one name. `register` could be its own fast change.

Questions for the owner

- Should a graceful stop warn once for each turn in flight?

Not checked

Factory's `turns.rs` (not in the local clone) and its call sites. ADR 0018 text. Nothing built or run.

# Attempts and duration of each step of a flow

A held part of the [management API](README.md). Nothing here is built. A UI of a user asks for it.

`GET /flows/{type}/{key}?include=steps` gives the steps from the journal, and the journal saves only when a step ended.
So nobody can see when a step began, how long it took, how often it was tried, or the error of a step with a retry
policy of its own.

- **Start, duration and attempts** need new fields in each entry of the journal.
- **The error of a step with a retry policy of its own.** The state keeps only the count (`tries`), and the error is in
  the log. To show it, the state needs a field; until then `lastError` is null for such a step.

Both change the state of every flow: a new `FLOW_VERSION`, both engines (`crates/cicada-actors/src/flow.rs` and
`typescript/src/flow/engine.ts`) and the cases of `fixtures/flows.json`. Do them together, as each new version stops
older nodes from running the flows. It needs an ADR.

What stays unseen even then: the step that runs now, as its id is known only to the flow's code until it is saved, and
the attempts of before a retry of the run, as the retry cuts the journal.

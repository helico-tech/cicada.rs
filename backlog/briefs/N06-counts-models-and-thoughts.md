# N06 — Counts, models and thoughts of an agent run

The design is in [the brief of N03](N03-agent-runs-in-the-stock-server.md#design).

## Problem

- `RunEnd` does not say when the counts of its door are not the last ones, so an app adds up too little.
- The door lets through every model of the catalog, and not only those that the run named.
- A team that may not store the thoughts of a model has no way to leave them out.

## Change

- `RunEnd.countsIncomplete: true` when the run had a door whose counts are missing, unreadable or not its last. The door
  writes `complete: true` in its last `usage.json` only.
- The door lets through the model of the run and those in `harness.models`. The runner points the other model names of
  Claude Code at the run's model.
- `[llm] keepThoughts = false`: the runner drops thoughts before it numbers the events, and from the copy of the session.
  An agent image that does not know the option refuses the run.
- `AGENTS_VERSION` 8, once.

## Done when

- [ ] A door that is killed gives a `RunEnd` with `countsIncomplete`, and an ordinary end does not have the field.
- [ ] A request for a model that the run did not name is refused, also when the catalog has it. A test on the pinned
      Claude Code shows which model names it asks for.
- [ ] With `keepThoughts = false` a recorded stream with thoughts leaves none in the log, the transcript, the outputs or
      the session, and a session without them can go on.
- [ ] ADR 0150, `docs/guide/agents.md`, the upgrade guide with the new build of both images, and the contracts.

## Check

```sh
cargo test -p cicada-sandbox
cargo test -p cicada-agents
CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture
```

## Out of scope

An estimate of what is missing; thoughts in files that the agent writes itself.

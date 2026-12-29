# R03 — Let transcript readers configure runtime access

## Problem

`AgentRunRoutes::build` reaches into `readers.places.runtime` to prevent a node that does not host the container type from asking its runtime. Direct Rust reads use the configured runtime without that route check.

## Change

Have the HTTP adapter supply the hosting fact and transcript setup decide runtime eligibility. Preserve both entry points (ADRs 0138 and 0149).

## Design

Configure readers for the node when binding routes, not on each poll. Keep `runs_elsewhere` store-only, including the case without outputs where stop still works. Keep direct `AgentRuns::transcript` reads independent of route hosting. The runtime says whether the container is present; the pin affects whether a failed probe matters. Keep that distinction, the shared follow limit and the archiver interval. Do not replace the field mutation with a public setter.

## Done when

- [ ] Inspect `route.rs`: it neither accesses `LogPlaces` nor mutates nested runtime configuration. Shared `log_reader.rs` is unchanged.
- [ ] Through the existing interfaces and fake runtime, verify no HTTP probe on a non-host, direct Rust access with a configured runtime, presence despite a remote pin, and absence versus a runtime outage. Add only missing cases.
- [ ] Route and transcript tests retain store fallback, retry limits, follow-slot release, reconnect by sequence and `cut`. The stock-server TypeScript scenario still passes in the work-loop E2E gate.

## Check

```sh
cargo test -p cicada-agents
cargo test -p cicada --all-features --test agent_runs
node --test typescript/test/agent-run.test.ts
```

## Out of scope

No unification of direct and HTTP eligibility, new adapter trait, change to log reading, event format, TypeScript or public interfaces.

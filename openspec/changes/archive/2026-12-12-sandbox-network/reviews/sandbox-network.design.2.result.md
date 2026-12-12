Verdict: not yet

**Blocking**

1. **Network removal contradicts the container-actor spec** (decision 2; container-actor delta). The live requirement "A deadline and errors in a row end a container" says "a removal SHALL keep trying"; the new scenario gives up at `max_errors`, and "the removal rule's max_errors" names no rule. Fix: MODIFY that requirement: the container's removal keeps trying; a network's stops at `max_errors` with a warning, counting from 0 once the container is gone.
2. **Silent departure from ADR 0097 part 3**, where the flow makes and removes the network. Here each container actor does (`ContainerJob::networks`). Good reason (only the pinned actor reaches the place's Docker); say it.

**Notes**

1. The label's value, the run's address, is not in `ContainerRequest`: say what the new optional field holds; it is contract.
2. Name the network as the container (prefix + random id): the E2E hooks and teardown remove only `cicada-rs-e2e-agent-*`, so a failed test leaves `cicada-run-*` networks eating Docker's ~30 address pools. The proposal's "a sweep removes one left behind" has no design; name `docker network prune --filter label=cicada.agent-run` in the handoff.
3. Spent address pools: Docker's status decides `notStarted` at once (400) or ~6 minutes of retries, then `failed`, holding permit and place. Check it; add a scenario.
4. "The last container removes the network" holds only while the second runs: Docker frees a network whose other container is created or exited. Say so.
5. Handoff misses `docs/architecture.md` (agents row: "no network") and the upgrade guide: Factory's test runtime `Silent` (`crates/factory/src/runs/pools.rs`) must add `remove_network`.

**Questions**

- Q1: Record the move off the flow as a line in this design (my pick) or a new ADR superseding ADR 0097 part 3?

**Not checked**

Nothing run. Docker's 403/409, spent-pool status and endpoint release: from memory. Factory's and skynet's Docker versions.

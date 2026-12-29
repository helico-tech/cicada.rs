# R03 — Let transcript readers configure runtime access

## Problem

`AgentRunRoutes::build` reaches into `readers.places.runtime` to prevent a node that does not host the container type from asking its runtime. Direct Rust reads use the configured runtime without that route check.

## Change

Have the HTTP adapter supply the hosting fact and transcript setup decide runtime eligibility. Preserve both entry points (ADRs 0138 and 0149).

## Design

Configure readers for the node when binding routes, not on each poll. Keep `runs_elsewhere` store-only, including the case without outputs where stop still works. Keep direct `AgentRuns::transcript` reads independent of route hosting. The runtime says whether the container is present; the pin affects whether a failed probe matters. Keep that distinction, the shared follow limit and the archiver interval. Do not replace the field mutation with a public setter.

### What a host sees

A host with `runs: &AgentRuns<R>` can still build the routes and read the same run directly. If `system` does
not host `R::CONTAINER_TYPE`, the HTTP reader uses the store alone. The Rust reader can still see live `delta`
events if the configured runtime has the container.

```rust
use futures::StreamExt;

let routes = runs.routes(system.clone());
if let Some(mut transcript) = runs.transcript(&system, "scan-42", 1).await? {
    while let Some(item) = transcript.next().await {
        let line = item?;
        println!("{} {}", line.seq, line.line);
    }
}
```

Nothing breaks. No change to public APIs, saved run state, stored logs or files. The SSE `id` stays the event's
`seq`, `Last-Event-ID` resumes after it, and `end` still carries `{}` or `{"cut":true}`. No migration.

### Which readers can ask the runtime

- In `route.rs`, `AgentRunRoutes::build` reads `system.hosted_types()` once. For each `Named`, compare its
  `containers` name with those types, not the run type or the door type. Map its optional readers through
  `Readers::for_routes(self, hosts_containers: bool) -> Self` before sharing the routes. Requests still clone
  the bound readers.
- In `transcript.rs`, make `Readers::places` private. The crate-only `for_routes` keeps the configured runtime
  only if the node hosts the containers. It consumes the routes' copy, never the `AgentRuns`. Keep the same
  `EventsOnly` store, output store, prefix, archiver interval and shared `Arc<Semaphore>` for `MAX_FOLLOWS`.
- `runs_elsewhere` supplies no runtime, so even a matching hosted type cannot enable one. Without outputs it
  supplies no readers: the three reads return 503 and stop still uses `Named::containers` without a reader.
- `AgentRuns::transcript` keeps passing fresh `self.readers()` straight to `transcript::read`. Neither that
  function nor the polling loop looks up hosted types.

### What a probe means

Keep `Run::look` and `cicada-containers/src/log_reader.rs` unchanged. For a live run with a container actor,
an eligible runtime checks the name and prefix label. Presence allows a follow even with a pin to another node.
Absence means read the store, not a failed read. A failed probe with a remote pin also falls back to the store.
With a local pin or none, `must_answer` is true: give stored lines first, then count unanswered probes when
there is no more to give. The sixth consecutive `DaemonUnavailable` ends the stream after five retries.

### Checks and alternatives

- Keep `a_node_that_does_not_host_the_containers_asks_no_runtime` in `tests/routes.rs`: the fake records no calls.
- `the_runtime_says_whether_a_viewer_follows` in `tests/transcript.rs` already reads directly on a non-host,
  with and without a remote pin, against both a shared runtime and an empty one.
- `a_runtime_that_does_not_answer_ends_the_stream` covers an outage without a pin. Exercise its 31-second
  retry check with a local pin too. For a remote pin, give the reader a separate `FakeRuntime` that fails
  `Method::List` with `DaemonUnavailable`. Verify it probes, stays open past 31 seconds of virtual time and
  delivers a later stored event from the healthy host's archiver.
- Retain the existing follow-slot, reconnect and `cut` tests. The work loop runs the stock-server E2E scenario.

Not chosen:

- A runtime setter would leave the route responsible for deciding when to disable the runtime.
- A hosting check in the shared read path would deny direct readers access to a shared runtime.
- Using the pin to skip the probe would miss live events on nodes that share a runtime.

## Done when

- [x] Inspect `route.rs`: it neither accesses `LogPlaces` nor mutates nested runtime configuration. Shared `log_reader.rs` is unchanged.
- [x] Through the existing interfaces and fake runtime, verify no HTTP probe on a non-host, direct Rust access with a configured runtime, presence despite a remote pin, and absence versus a runtime outage. Add only missing cases.
- [x] Route and transcript tests retain store fallback, retry limits, follow-slot release, reconnect by sequence and `cut`. The stock-server TypeScript scenario still passes in the work-loop E2E gate.

## Check

```sh
cargo test -p cicada-agents
cargo test -p cicada --all-features --test agent_runs
node --test typescript/test/agent-run.test.ts
```

## Out of scope

No unification of direct and HTTP eligibility, new adapter trait, change to log reading, event format, TypeScript or public interfaces.

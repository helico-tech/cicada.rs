# F01 — A flow run has a handle: start it, await its result, cancel it

Source: developer-experience review, 2026-12-24. This task needs a design first.

## Problem

- `FlowRun::start(&self, api: &dyn ActorApi, input) -> Result<bool, ActorApiError>`
  (`crates/cicada-actors/src/flow.rs:329`) needs an `ActorApi` (`crates/cicada/src/runtime/actor_api.rs:76`). That
  trait is implemented for `ActorSystem` (`actor_api.rs:158`) and for `HttpActorApi`
  (`crates/cicada-client/src/actor_api.rs:131`), which needs a `Worker` (`:70`). `ActorClient` does not implement it,
  so host code that holds only the HTTP client cannot start a run the way the guide shows.
- Nothing awaits a result. A caller reads the `FlowState` and polls: `FlowState::outcome` (`flow.rs:1119`),
  `ActorClient::wait_state` (`crates/cicada-client/src/lib.rs:339`), which has no deadline. The newcomer wrote that
  loop by hand.

## Change

One handle for a run, the same from a node and over HTTP. As a user writes it (the design fixes the names):

```rust
let run = FlowRun::<Onboarding>::named("user-42").start(&api, input).await?;   // api: &ActorSystem or &ActorClient
match run.result(Duration::from_secs(30)).await? {
    FlowOutcome::FlowDone { output, .. } => println!("{output:?}"),
    other => println!("{other:?}"),
}
run.cancel().await?;
let status = run.status().await?;
```

- A run that already exists is not an error: the handle attaches to it, as `start` returns `false` today.
- `result` returns when the run is done, cancelled or failed, and gives a timeout error of its own when the time
  runs out. Polling with a short backoff is enough for the first version.
- A handle can be made for a run somebody else started: `FlowRun::<F>::named(key).handle(&api)`.

## Done when

- [ ] A test with `TestActors` on virtual time: start, `result` gives the output; a failing flow gives `FlowFailed`
      with its reason; `cancel` gives `FlowCancelled`.
- [ ] A test: `result` with a short timeout on a run that sleeps returns the timeout error and leaves the run alone.
- [ ] A test against a served node through `ActorClient` alone, without a `Worker`: start and `result`.
- [ ] The flow section of `docs/guide/actors.md` starts a run and awaits it with the handle, as a doctest that
      compiles against `ActorClient`.
- [ ] `FlowRun::start_in` and `start_child_in` (from inside a turn) work as before.

## Check

```sh
cargo test -p cicada-actors --all-features flow
cargo test -p cicada-client --all-features
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs
```

## Out of scope

Signals and retry on the handle: F04 and F07 add them. HTTP routes for flows: F02.

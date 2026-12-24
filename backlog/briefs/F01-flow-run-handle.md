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

- [x] A test with `TestActors` on virtual time: start, `result` gives the output; a failing flow gives `FlowFailed`
      with its reason; `cancel` gives `FlowCancelled`.
- [x] A test: `result` with a short timeout on a run that sleeps returns the timeout error and leaves the run alone.
- [x] A test against a served node through `ActorClient` alone, without a `Worker`: start and `result`.
- [x] The flow section of `docs/guide/actors.md` starts a run and awaits it with the handle, as a doctest that
      compiles against `ActorClient`.
- [x] `FlowRun::start_in` and `start_child_in` (from inside a turn) work as before.

## Check

```sh
cargo test -p cicada-actors --all-features flow
cargo test -p cicada-client --all-features
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs
```

## Out of scope

Signals and retry on the handle: F04 and F07 add them. HTTP routes for flows: F02.

## Design

**What a user writes.** The same from a node (`&system`), over HTTP (`&client`) and in an `App` hook (`&*api`):

```rust
let client = ActorClient::new("https://onboarding.internal");
let run = FlowRun::<Onboarding>::named("user-42").start(&client, input).await?;   // FlowHandle<'_, Onboarding>
match run.result(Duration::from_secs(30)).await {
    Ok(FlowOutcome::FlowDone { output, .. }) => println!("{output:?}"),
    Ok(FlowOutcome::FlowFailed { reason, .. }) => println!("failed: {reason}"),
    Ok(FlowOutcome::FlowCancelled { .. }) => println!("cancelled"),
    Err(ActorApiError::TimedOut(why)) => println!("{why}"),   // the run goes on
    Err(e) => return Err(e.into()),
}
```

| `FlowHandle<'a, F>` | Gives |
| --- | --- |
| `FlowRun::handle(&api)` | A handle for a run somebody else started. No call is made, so it cannot fail |
| `created() -> bool` | Whether this `start` made the run: the `bool` of today. `false` when it found one, and on a `handle` |
| `run() -> &FlowRun<F>` | The ref, for `client.state(run.run())` and the like |
| `status().await` | `FlowStatus` now |
| `result(timeout).await` | `FlowOutcome<F::Output>`, the type a flow's caller gets already |
| `cancel().await` | `()` once the `Cancel` is queued. `result` then waits for the cleanup. An ended run ignores it |

Every call returns `Result<_, ActorApiError>`, one error type for start, wait and cancel. It is `#[non_exhaustive]`
and gets one kind, `TimedOut(String)`: ``onboarding/user-42 had not ended after 30s: it is running``. K02 can use it too.

**How `result` waits.** It reads the state at once, then after 50 ms, doubled up to 1 s. The timeout covers all of it,
a read that hangs included. `Unavailable` is asked again; when time runs out the text has it: ``… after 30s: the
last read failed: unavailable: …``. A run that does not exist, or was deleted or removed itself, is `NoSuchInstance` at
once. A state that does not decode is `Fatal`. It only reads, so dropping it or a timeout leaves the run alone.

**How it reaches `ActorClient`.** `ActorApi` asks for a node id and hosted types, which a plain client does not have.
So the calls move to a trait under it, also object-safe:

```rust
pub trait ActorCalls: Send + Sync {          // cicada; for ActorSystem, ActorClient and HttpActorApi
    async fn create_actor_with(…); async fn send_message(…); async fn watch(…);       // as today
    async fn read_state(&self, address: &ActorAddress) -> Result<Option<Value>, ActorApiError>;   // new
}
pub trait ActorApi: ActorCalls { fn node_id(…); fn hosted_types(…); fn store_node(…) }
```

`FlowRun::start` and `handle` take `&dyn ActorCalls`. A `&dyn ActorApi` converts by itself (checked with rustc).
The HTTP code moves from `HttpActorApi` to `ActorClient`; statuses map to errors as today, and `read_state` is
`GET /actors/{path}`. The typed calls of `dyn ActorApi` stay. `start_in` and `start_child_in` are not touched.

**A limit: the `worker` token.** `GET /actors/{type}/{key}` is an `operator` route, so in a worker over HTTP with a
`worker` token `start` and `cancel` work, and `status` and `result` are `Fatal` with the 403. I leave the scope as it
is and say so in the docs; F02 decides the scopes for flow runs.

**On the wire.** Nothing changes, so no ADR: `docs/architecture.md`, `core.md`, `http.md` and `actors.md` get the text.

**What breaks for users.**

- `start` returns the handle: `if run.start(…).await?` becomes `if run.start(…).await?.created()`.
- A host's own `ActorApi` splits its `impl` in two and adds `read_state`.
- Calls of `create_actor_with`, `send_message` and `watch` on a concrete `HttpActorApi` need `use cicada::ActorCalls`.

**Tests.** `crates/cicada-actors/tests/flow_handle.rs` on virtual time: `TestActors` runs nothing in the background, so
a test drives the node, then or beside `result`; the guide says this. `crates/cicada-client/tests/flow_run.rs` against a
served node (`cicada-actors` as a dev-dependency). Asserts on the `bool` of `start` get `.created()`, in
`flow.rs`, `flow_runs.rs`, `flow_keep.rs`, the E2E suite and one block of `actors.md`.

**Not taken.**

- `ActorApi` for `ActorClient` with an empty type list and a made-up node id: a hook that trusts them would be misled.
- A trait of `cicada-actors` for both: it would have to depend on the client crate, or the other way round.
- An owned handle: needs an `Arc` or a type parameter. A task that outlives the borrow calls `run.handle(&api)` itself.
- An error type of its own for `result`: a second type to match, for one more kind.
- `Option` for a missing run in `status` and `result`: one more layer to unwrap for what is nearly always a mistake.
- The change stream instead of polling: an open connection per wait, and no replay (ADR 0035).
- `ensure` of the ready-made actors on `&dyn ActorCalls`: the same small change, but not asked here.

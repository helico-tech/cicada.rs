# Docs handoff for actor-system-trait

Version: 0.29.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

- New object-safe trait `cicada::ActorApi` (`cicada::runtime::ActorApi`), `async_trait`, `Send + Sync`, implemented
  by `ActorSystem` (ADR 0086). Six calls:
  - `node_id(&self) -> &NodeId` and `hosted_types(&self) -> BTreeSet<TypeName>`: as the struct's;
  - `create_actor_with(address, state, options) -> Result<bool, ActorApiError>`: `true` when created, `false` when the
    actor existed and was left untouched;
  - `send_message(to, message_type, payload, options) -> Result<SendReceipt, ActorApiError>`: a new
    `cicada::runtime::SendReceipt { id, deliver_at: Option<Timestamp>, duplicate }`, with the fields and derives of
    `cicada_client::SendReceipt`; a repeated id is `Ok` with `duplicate: true`, the same id for another target or
    message type is `Invalid`;
  - `watch(target, watcher) -> Result<bool, ActorApiError>`: `true` when the watch is new;
  - `store_node(&self) -> Option<ActorSystem>`: `None` by default, `Some(node)` on the store.
- Typed `create`, `create_with`, `send` and `send_with` are inherent methods of `dyn ActorApi`: no import needed on an
  `Arc<dyn ActorApi>`. On the struct, its own methods with the store's result enums still win.
- `cicada::ActorApiError` (`#[non_exhaustive]`, `Clone`, each kind with a detail string), defined by what failed:
  `NoSuchType` (the type is not registered), `NoSuchInstance` (the target instance does not exist), `Invalid` (malformed
  or refused by a check: payload, schema, limits, an id conflict, a watcher type without `Failed`/`Stopped`; the caller
  must change it), `Unavailable` (temporary; a retry can fix it; a mutation may have applied), `Fatal` (a retry cannot
  fix it and it is not the caller's input: corrupt stored data, a node that cannot start, later refused credentials).
  On the store: `StoreError::Unavailable` is `Unavailable`, `StoreError::Corrupt` and `OpError::Start` are `Fatal`. This
  differs from `SourceError`, which calls corrupt data `Unavailable`; `SourceError` is unchanged.
- The store side calls the unchecked `create_actor_with`/`send_message` (no schema check for types the node does not
  host); the HTTP side (`http-actor-system`) goes through the HTTP door, which checks the schema (ADR 0026).
- **BREAKING:** `App::on_start(FnOnce(Arc<dyn ActorApi>) -> Fut)` and `App::task(name, FnOnce(Arc<dyn ActorApi>,
  Stopping) -> Fut)`. `App::http` keeps `&ActorSystem`. A refusal that passed a `?` before (`CreateActorResult::NoSuchType`
  was `Ok`) now fails the hook.
- `worker --server` still refuses hooks and tasks (exit code 2, before any request); the message is now "a worker over
  HTTP cannot run App::on_start or App::task: it has no actor API to give their functions yet; …".
- The sample service's start hook now uses the trait (no behaviour change).

Proof: `crates/cicada/tests/actor_api.rs` (create twice, duplicate receipt, `NoSuchType` for create/send/watch,
`NoSuchInstance` for send/watch, each `Invalid` case, watch twice, identity and `store_node`, a closed `MemoryStore`
`Unavailable`, a contract conflict `Fatal`); `crates/cicada/src/tests/sqlite/actor_api.rs` (corrupt row `Fatal`, the
`OpError` mapping); `crates/cicada-app/tests/tasks.rs`
(`a_task_starts_after_on_start_finds_its_actor_and_runs_before_serve_listens`: create through the trait, read through
`store_node()`), `crates/cicada-app/tests/app.rs`, `crates/cicada-app/tests/worker_http.rs` (refusal, exit code 2).

## 1. The background-task block of the app guide

**Where.** `docs/guide/app.md`, `Run it as a binary`, **Background tasks** and its Rust block.
**Text.** Prose: "It gets the node as an `Arc<dyn ActorApi>` and a `Stopping`, …"; work beyond the trait's calls
takes the node from `system.store_node()`, which is `None` where there is no store. The block is in Blocking below.
**Caveats.** `store_node()` is `None` in a worker over HTTP once `http-actor-system` lands.

## 2. Host hooks

**Where.** `docs/guide/app.md`, **Host hooks**.
**Text.** `on_start` gets the node as an `Arc<dyn ActorApi>` (ADR 0086): `system.create(&r, &state).await?` is `true`
when it created the actor and `false` when it existed; a refusal (`NoSuchType`, `Invalid`, …) is an error, so `?`
stops the start on it. Store-only work: `system.store_node()`.
**Caveats.** The HTTP worker's refusal sentence (line ~181) keeps its meaning until `http-actor-system`.

## 3. The placement member block of the actors guide

**Where.** `docs/guide/actors.md`, `Placement pool`, the member block. The replacement is in Blocking below.
**Text.** The member needs the node on the store: `member.run(node, …)` with `node = system.store_node()`.
**Caveats.** A member cannot run in a worker over HTTP.

## 4. OrphanWatch and the log archiver

**Where.** `docs/guide/containers.md`, the OrphanWatch paragraph ("with the node's `ActorSystem` and
`stopping.wait()`").
**Text.** "…as an app task, with the node from `system.store_node()` and `stopping.wait()` as the stop, …". The log
archiver block compiles unchanged (`_system`).
**Caveats.** None.

## 5. Architecture and the core guide

**Where.** `docs/architecture.md`, the app layer ("`on_start` and `App::task`, which need an `ActorSystem`"); a new
section in `docs/guide/core.md`, near `Open a store and run a node`, on `ActorApi`.
**Text.** `on_start` and `App::task` take an `Arc<dyn ActorApi>`; the core guide names the six calls, the results
(`bool`, `SendReceipt`, `bool`), the five error kinds and what each means, the typed methods of `dyn ActorApi`, and
`store_node()` for the rest. Example, from `crates/cicada/tests/actor_api.rs`:

```rust,ignore
let api: &dyn ActorApi = test.system();
assert!(api.create(&counter("c1"), &CounterState::default()).await?);   // created
assert!(!api.create(&counter("c1"), &CounterState::default()).await?);  // existed
let first = api.send_with(&counter("c1"), CounterMsg::Add { amount: 2 }, with_id("m-1")).await?;
let again = api.send_with(&counter("c1"), CounterMsg::Add { amount: 2 }, with_id("m-1")).await?;
assert!(again.duplicate);
```

**Caveats.** On the struct, `system.create(…)` still returns `CreateActorResult`; through the trait it returns `bool`.

## 6. Upgrade note for 0.29.0

**Where.** `docs/how-to/upgrading.md`, a 0.29.0 section.
**Text.** Hooks and tasks take `Arc<dyn ActorApi>`: a hook that matched `CreateActorResult`, `SendResult` or
`WatchResult` matches `bool`/`SendReceipt`/`bool`; a refusal is now an error; a call not on the trait goes through
`system.store_node().expect(…)` (or handles `None`); `member.run(system, …)` becomes `member.run(node, …)`.
**Caveats.** No schema or wire change.

## Blocking

1. `cargo test -p cicada-examples --doc`, `AppGuideDoctests`: `docs/guide/app.md`, `Run it as a binary`, the
   background-task block (`system.now()` is not on the trait). Proposed replacement of the `.task(…)` call:

   ```rust,no_run
   use std::time::Duration;

   use cicada_app::App;
   use cicada_examples::sync::ReportsActor;

   fn main() -> std::process::ExitCode {
       App::new()
           .host(ReportsActor)
           .task("runner", |system, stopping| async move {
               // Store-only calls need the node on the store; over HTTP there is none.
               let node = system.store_node().ok_or_else(|| anyhow::anyhow!("the runner needs the store"))?;
               loop {
                   tokio::select! {
                       () = stopping.wait() => return Ok(()), // the stop began: end in good order
                       () = tokio::time::sleep(Duration::from_secs(5)) => {
                           let _ = node.now().await?; // take outside work here, using the node
                       }
                   }
               }
           })
           .run()
   }
   ```

   (`App::task`'s rustdoc example in `crates/cicada-app/src/lib.rs` uses the same shape and compiles.)

2. `cargo test -p cicada-examples --doc`, `ActorsGuideDoctests`: `docs/guide/actors.md`, `Placement pool`, the member
   block (`member.run(system, …)` wants an `ActorSystem`). Proposed replacement of the task:

   ```rust,ignore
   Ok(App::new().node_config(config).task("placement", move |system, stopping| async move {
       let node = system.store_node().ok_or_else(|| anyhow::anyhow!("a placement member needs the store"))?;
       member.run(node, stopping.wait()).await;
       Ok(())
   }))
   ```

No other doctest, link, guarantee row or skill route fails: `cargo test -p cicada-examples --doc` fails exactly these
two blocks (54 passed, 2 failed).

## Status

- Finishing checks: `cargo fmt --all --check` clean; `cargo clippy -p cicada -p cicada-app -p cicada-sample-service
  --all-targets --all-features -- -D warnings` clean; `cargo test -p cicada --all-features` with PostgreSQL 1933
  passed, 0 failed; `cargo test -p cicada-app --all-features` 209 passed, 0 failed; `cargo test -p
  cicada-sample-service` 38 passed, 0 failed; E2E `ClusterExamplesTest` (the sample's start hook makes the pricing
  and payments singletons the carts and sagas use) 5 passed; `openspec validate actor-system-trait --strict` valid;
  `cargo doc -p cicada --no-deps` without warnings.
- `cargo test -p cicada-examples --doc`: 54 passed, 2 failed, exactly the two Blocking blocks (task 4 stays unticked).
- Everything above is proposed text; no protected file was edited. The two Blocking blocks wait for the docs
  session's fixes.

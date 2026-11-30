# Design

`App::on_start` and `App::task` hand their functions an `ActorSystem`, the node on the store, so `worker --server`
refuses them (ADR 0042, ADR 0064). Factory wants the same start-up code in a VM worker over HTTP. The owner's
direction: one API, two implementations. This change adds the API as a trait, implements it for the store node and
gives it to the hooks; `http-actor-system` adds the implementation over HTTP. The picks are mine, under the owner's
standing autonomy.

## Decisions

1. **Keep the struct `ActorSystem`; add an object-safe trait `ActorApi`** in `cicada::runtime`, re-exported at the
   crate root, written with `async_trait` and `Send + Sync`, as `TurnSource` (ADR 0039). The name sits next to
   `cicada_axum::actor_api()`, the router that serves these calls over HTTP; that is the same API in another form, a
   function in another crate, so the names do not clash in code and the match helps. Not taken: renaming the struct
   to `Node` and calling the trait `ActorSystem` (breaks every `ActorSystem::builder` in the guides, axum, the
   ready-made actors and the examples, for a name); `Actors` (close to `cicada-actors`, `TestActors` and the private
   `orphans::Actors`); `ActorAccess` or `ActorPort` (new words for an API the docs already call the actor API).
2. **Six calls, Factory's scope.** `node_id()` (the node's id, or later the worker's), `hosted_types()`,
   `create_actor_with(address, state, options)`, `send_message(to, message_type, payload, options)`,
   `watch(target, watcher)`, and `store_node() -> Option<ActorSystem>`, `None` by default, `Some` on the store. The
   store-only work of a hook (reads, operator calls, `PlacementMember::run`, `OrphanWatch::run`) gets the node from
   `store_node()`. A later change adds a call when a user needs it and HTTP has its route. `node_id` is beyond
   Factory's four: both sides have one, and the sample logs it. Not taken: all fifty calls (most have no user over
   HTTP, and their results differ); no `store_node` (store-only tasks would have no way left).
3. **Results both sides can give:** `create_actor_with` is `true` when it created and `false` when the actor existed;
   `send_message` is a new `SendReceipt { id, deliver_at, duplicate }`, with the fields and derives (`Debug, Clone,
   PartialEq, Eq`) of the client's, so `http-actor-system` can make the client's a re-export of it; `watch` is `true`
   when the watch is new. These are what the HTTP answers carry. Not taken: the store's enums (HTTP cannot fill
   `Exists(ActorRecord)`, `Accepted(Message)` or `IdConflict(Message)`); richer HTTP answers (a wire change).
4. **One error, `ActorApiError`, `#[non_exhaustive]`, each kind with its detail, defined by what failed, not by an
   implementation** (the rustdoc carries these words): `NoSuchType`, the type is not registered; `NoSuchInstance`,
   the target instance does not exist; `Invalid`, the request is malformed or refused by a check (payload, schema,
   limits), so the caller must change it; `Unavailable`, a temporary failure a retry can fix (a mutation may have
   applied); `Fatal`, a failure a retry cannot fix and that is not the caller's input (credentials refused, corrupt
   stored data, a node that cannot start). Refusals are errors, so `?` in a hook stops on them; today
   `CreateActorResult::NoSuchType` passes a `?`. The store maps: `NoSuchType` and `NoSuchInstance` of each result to
   their kind; `InvalidState`, `InvalidAddress`, `UnknownType`, `InvalidPayload`, `IdConflict`, `NotAWatcher`,
   `OpError::Invalid` and `StoreError::Invalid` to `Invalid`; `StoreError::Unavailable` to `Unavailable`;
   `StoreError::Corrupt` and `OpError::Start` to `Fatal`. That differs from `SourceError`, which calls corrupt data
   `Unavailable`; `SourceError` stays as it is. `Duplicate` is `Ok` with `duplicate: true` and `Exists` is
   `Ok(false)`. HTTP follows `cicada-client`'s `turns.rs`: 400, 409, 413 and 422 are `Invalid`; 408, 429, 502, 503,
   504, transport errors and timeouts are `Unavailable`; 401, 403, 500 and any other status are `Fatal`; a 404 by its
   problem type. Not taken: `OpError` and the result enums (HTTP has no store error); `SourceError` (no not-found
   kinds); an error per call.
5. **Typed calls are inherent methods of `dyn ActorApi + '_`:** `create`, `create_with`, `send` and `send_with`
   encode the ref, state and message as the struct's do and call the raw method; an encoding failure is `Invalid`.
   They need no import. On the struct the inherent methods with the store's results still win. The store side calls
   the unchecked `create_actor_with` and `send_message`; the HTTP door also checks state and payload against the
   registered schema (ADR 0026), so for types the node does not host HTTP is stricter. The trait docs say so. Not
   taken: generic trait methods with `where Self: Sized` (not callable on `dyn`); an `ActorApiExt` trait (an import
   in every hook).
6. **Hooks take `Arc<dyn ActorApi>`:** `on_start(FnOnce(Arc<dyn ActorApi>) -> Fut)` and
   `task(name, FnOnce(Arc<dyn ActorApi>, Stopping) -> Fut)`; `App` passes the started node. `dyn`, because one `App`
   picks its mode from flags at run time, after the hooks are registered; `Arc`, because a task keeps it across awaits
   and clones it. Not taken: a generic `App<S>` (one binary runs both modes); `&dyn` (cannot live in a `'static`
   future); a newtype handle (a type without behaviour). `App::http` keeps `&ActorSystem`: it is `serve` only.
   The builder fixes `App::task`'s rustdoc example (`system.now()`, `crates/cicada-app/src/lib.rs:236`).
7. **`worker --server` still refuses hooks and tasks** (exit code 2, before any request), until `http-actor-system`.
   The builder rewrites the message (`lib.rs:340`, today "need an ActorSystem"): a worker over HTTP has no actor
   API yet. ADR 0042 and 0064 stay; ADR 0086 amends the hooks' argument.
8. **BREAKING, in 0.29.0** with `container-start-reply-route`. A hook that matched a result enum matches the new
   results; one that used a store-only call takes `system.store_node()` first; `member.run(system, …)` becomes
   `member.run(node, …)`. The CHANGELOG names it. Decisions 1 to 6 are in
   [ADR 0086](../../../docs/adr/0086-one-actor-api-for-start-up-code.md).

## Tests

In `crates/cicada/tests/actor_api.rs`, public API only, on virtual time with `TestActors`, through `&dyn ActorApi`:

- `create` is `true`, then `false`; `send` gives a receipt, and the same id again gives `duplicate: true`.
- An unregistered type is `NoSuchType`; a send to an absent instance and a watch by one are `NoSuchInstance`; a bad
  state, an unknown message type, a bad payload, an id conflict and a watcher without `Failed` are `Invalid`.
- `watch(Every, …)` is `true`, then `false`; `hosted_types`, `node_id` and `store_node` match the struct.
- A node on a `MemoryStore` closed with `Store::close` is `Unavailable`; a node whose contract conflicts is `Fatal`.

In `crates/cicada/src/tests/sqlite`, with `TempDb::exec`: an actor whose stored state is `'{not json'` is `Fatal` on
a second create (its `Exists` answer reads the row). A unit test there maps each `OpError` to its kind.

In `crates/cicada-app/tests`: the hooks and tasks tests take the new argument; an `on_start` creates through the trait
and a task reads through `store_node()`; the HTTP refusal tests keep their exit code. `sample-service`'s `start` uses
the trait, and its E2E class runs unchanged.

## Look-ahead: `http-actor-system`

The HTTP fit is checked: create is `PUT /actors` (`created`), send is `POST .../messages` (the receipt's fields),
watch is `PUT /watches` (new or not); all six calls work with today's routes. It needs a small wrapper, not a bare
`impl ActorApi for ActorClient`: the client, the worker's id (`WorkerConfig::worker_id`) for `node_id`, and the
worker's hosted types; `store_node` stays `None`.

## Docs this breaks

- `docs/guide/app.md`, Run it as a binary, the background-task block (`.task("runner", …)` calls `system.now()`, not
  on the trait).
- `docs/guide/actors.md`, Placement pool, the member block (`member.run(system, stopping.wait())` wants the struct).
- Prose: app.md's **Host hooks** and **Background tasks** ("gets the node's `ActorSystem`") and the HTTP worker's
  refusal; containers.md's OrphanWatch paragraph ("with the node's `ActorSystem`"); architecture.md's app layer
  ("which need an `ActorSystem`"); a core-guide section on `ActorApi`; the 0.29.0 upgrade note. The log archiver
  block compiles (`_system`). No link, guarantee row or skill route breaks.

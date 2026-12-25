# 0086. One actor API for start-up code

Date: 2026-11-29

## Status

Accepted for `actor-system-trait`. Amends [ADR 0064](0064-background-tasks-of-an-app.md) and
[ADR 0042](0042-app-workers-over-http.md) in the argument of `App::on_start` and `App::task`; a worker over HTTP
still refuses them until `http-actor-system`. No guarantee or wire format changes.
Refined on 2026-12-24: the calls on actors (`create_actor_with`, `send_message`, `watch` and the new `read_state` and
`delete_actor`) live in the trait `ActorCalls`, which `ActorApi` extends with `node_id`, `hosted_types` and
`store_node`. A plain `ActorClient` has no node id and hosts no types, so it could not implement `ActorApi`; it
implements `ActorCalls`, and code that only calls actors, such as `FlowRun::start` and `Permits::ensure`, takes a
`&dyn ActorCalls`. Hooks still get an `Arc<dyn ActorApi>`. `ActorApiError` has the kind `TimedOut`, for waits built on
these calls.
Refined on 2026-12-25 (task K07): the typed `create`, `create_with`, `send`, `send_with` and `send_to` of `ActorSystem`,
and its `watch`, go through `ActorCalls`: they return `bool` and `SendReceipt`, and every refusal is an `ActorApiError`
whose text names the actor, and what to do where there is a cure. `?` on the old `Ok(SendResult::NoSuchInstance)` hid a
send that did nothing. The raw `create_actor…` and `send_message…` keep their result enums, for the HTTP layer and for
code that must tell the refusals apart; the raw watch is `set_watch`. These enums are `#[must_use]`. The answers over
HTTP do not change.

## Context

`App::on_start` and `App::task` hand their functions an `ActorSystem`, the node on the store, so a worker over HTTP
cannot run them. Factory wants the same start-up code (create, send, watch) in workers without database access. The
owner asked for one API with two implementations: the store node now, HTTP later.

## Decision

- An object-safe trait `ActorApi` (`async_trait`, `Send + Sync`) sits next to the struct `ActorSystem`, which keeps
  its name and its methods. It has `node_id`, `hosted_types`, `create_actor_with`, `send_message`, `watch`, and
  `store_node`, the node on the store when there is one (`None` by default). A call is added when a user needs it and
  HTTP has its route.
- Its results are what both sides can give: `true` when created, a `SendReceipt { id, deliver_at, duplicate }`, `true`
  when a watch is new. An existing actor and a repeated send id are `Ok`. `SendReceipt` has the client's fields and
  derives, so the client's can become a re-export.
- One error, `ActorApiError` (`#[non_exhaustive]`), each kind with its detail and defined by what failed, the same
  in every implementation: `NoSuchType`, the type is not registered; `NoSuchInstance`, the target instance does not
  exist; `Invalid`, the request is malformed or refused by a check (payload, schema, limits); `Unavailable`, a
  temporary failure a retry can fix (a mutation may have applied); `Fatal`, a failure a retry cannot fix that is not
  the caller's input (credentials refused, corrupt stored data). Refusals are errors. HTTP classifies statuses as
  `cicada-client`'s turn source does.
- Typed calls (`create`, `create_with`, `send`, `send_with`) are inherent methods of `dyn ActorApi`, so a hook needs
  no extra import.
- `App::on_start` and `App::task` give their functions an `Arc<dyn ActorApi>`. `App::http` keeps `&ActorSystem`.

## Consequences

- Start-up code written against `ActorApi` runs on any implementation; store-only work asks `store_node()` and must
  handle `None`.
- BREAKING for hosts: a hook that matched `CreateActorResult`, `SendResult` or `WatchResult`, or used a store-only
  call, changes; a refusal that passed a `?` now fails the hook.
- A required method added to the trait breaks other implementations; new calls ship in a release that names them.
- The trait is open, not sealed: `cicada-client` implements it in `http-actor-system`, through a wrapper of the
  client, the worker's id and its hosted types.
- For types the node does not host, the HTTP side is stricter: it checks state and payload against the registered
  schema (ADR 0026), and the store side does not.
- Corrupt stored data is `Fatal` here and `Unavailable` in `SourceError`; the two errors serve different callers.

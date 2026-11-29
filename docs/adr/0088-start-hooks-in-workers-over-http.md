# 0088. Start hooks in workers over HTTP

Date: 2026-11-29

## Status

Proposed for `http-actor-system`. Supersedes in part [ADR 0042](0042-app-workers-over-http.md) (its refusal of
`on_start` hooks in HTTP mode) and [ADR 0064](0064-background-tasks-of-an-app.md) (its refusal of tasks in a worker
over HTTP). Builds on [ADR 0086](0086-one-actor-api-for-start-up-code.md) and
[ADR 0087](0087-scoped-bearer-tokens-for-serve.md). No guarantee or wire format changes.

## Context

ADR 0086 hands `App::on_start` and `App::task` an `Arc<dyn ActorApi>`, but a worker over HTTP still refuses them,
because it had no implementation of that API. Factory wants one `App` that runs the same start-up code on a store node
and in a VM worker that reaches the server with a worker token. Every call of the trait fits a route that the worker
scope of ADR 0087 already covers.

## Decision

- `cicada-client` has `HttpActorApi`: an `ActorClient` with the id and hosted types of a `Worker`, implementing
  `ActorApi`. Create is `PUT /actors/{address}`, send `POST /actors/{address}/messages`, watch `PUT /watches`;
  `store_node()` is `None`. No new route.
- Its errors follow the response's HTTP status as the client's turn source does, except that `409` is `Invalid`
  (an id conflict is the caller's) and a `404` depends on the problem type: `no-such-type` or `no-such-instance` is
  that kind, any other `Fatal`. `fixtures/status.json` gains this classification as an `actorApi` member, still
  format 1 (ADR 0047).
- The trait adds no retry. A send keeps the client's own retry with the same id, three attempts; `Unavailable` goes
  to the caller.
- `worker --server` runs the hooks with it after the worker started (contracts registered, leasing on), in order,
  then the tasks, as a worker on the store does. A hook error stops the worker and fails the command; a stop during a
  hook ends it with success. Each hook and the tasks race the stop and the worker's own end: a worker that stops by
  itself during either fails the command. At a stop, `Stopping` is set and the worker and the tasks stop together
  within the grace period; a task that ends early fails the command.

## Consequences

- One `App` runs its start-up code in `serve`, in a worker on the store and in a worker over HTTP. Code that needs a
  store-only call asks `store_node()` and must handle `None` itself.
- A worker token can now create, send and watch from start-up code; ADR 0087 already allowed those routes.
- A hook over HTTP sees the HTTP side's stricter checks (ADR 0086) and transport failures as `Unavailable`; a hook
  that retries a send gives it an id.
- The usage error and its help sentence go; nothing that ran before changes behaviour.

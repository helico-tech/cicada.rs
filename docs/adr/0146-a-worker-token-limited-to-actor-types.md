# 0146. A worker token limited to actor types

Date: 2026-12-27

## Status

Accepted (2026-12-27, task N01). Amends [ADR 0087](0087-scoped-bearer-tokens-for-serve.md), which left tokens per type
for a later change, and [ADR 0126](0126-a-read-scope-and-names-on-tokens.md): a `worker` line may have more fields, and
a token in a variable of the stock server has no space. No guarantee, wire format, stored format or schema changes.

## Context

A `worker` token leases, creates and sends for every type. One node can serve programs that should not have the same
rights: a runner that holds Docker and a key, and an app that only starts runs which the runner does.

## Decision

- **Two words after the name on a `worker` line**, each as often as needed: `hosts=TYPE`, or `hosts=PREFIX.*` for the
  types below `PREFIX`, and `calls=TYPE` with a whole name. Hosting a type includes calling it. One word limits the
  token; a line without words is as before. The start fails for another word, and for a word on a line that also has
  `read` or `operator`. The variable `CICADA_WORKER_TOKEN` of the stock server takes the same words after a token.
- **What a request needs:**

| Route | A limited token |
| --- | --- |
| `GET /types`, `/types/{name}`, `/flows/types`, `/node`, `/openapi.json` | nothing more |
| `PUT /types/{name}` | hosts the type |
| `POST /leases` | hosts every type in the body |
| `POST /leases/renew`, `/release`, `/complete` | hosts the type of the actor |
| `PUT /actors/{type}/{key}` | calls the type; a flow run and a container job start new |
| `POST /actors/{type}/{key}/messages` | calls the type |
| `PUT /watches` | hosts the type of the watcher, and may watch the target |
| `/flows/{type}/{key}`, `/signals`, `/cancel`, `/retry` | calls the type; `include=results` needs that it hosts it |
| `GET /containers/{type}/{key}`, `/log`, `/log/stream` | calls the type and does not host it |
| Every other route | closed, also one that is added later, that a host adds, or that a host puts under a prefix in `App::routes` |

- **The effects of a turn follow the same rules**: a send, a create and a new watch as their routes; a pause, a resume,
  a purge and a delete need that it hosts the type. Its own state, its own stop, a cancel of its own messages and the
  end of a watch are free.
- **A watch names one actor of a type that it calls, or a prefix inside its own `hosts=….*`**, as a prefix also matches
  the types below it. `*` is refused.
- **What it only calls starts new.** A create by a token that does not host the type has the input of the flow run or
  the request of the container job, and every other field is absent or empty. That is what `FlowState::new`,
  `ContainerState::new` and the steps of a flow write. A type that is not registered cannot be told apart, so its create
  is refused.
- **Saved step results belong to the host.** Who calls a run reads its status, its output, its input and its steps
  without their results.
- **The routes of one container job** serve a limited token the types that it calls and that others host.
- **A refused request is a `403`** of the type `forbidden`. Its detail names the token, the type and the words of the
  line. **A refused effect is the result `rejected`**, not retryable, with the same text, and nothing of the report is
  applied. A worker reports that failure, as it does for every rejected commit, so the message ends `failed` with the
  reason, and a retry works once the line is right.
- **The check is in the HTTP API** and not in `ActorSystem` or the store: code in the node has no caller. The limit is
  in the extensions of the request and not in `CallerView`, so `GET /node` does not show it.

## Consequences

- **A type in `calls=` acts with the rights of its host.** Every ready-made actor that the stock server hosts sends to,
  or creates, an actor that its caller names: a message that the caller writes, a failed message again, a run of a flow,
  or its own answer as a message of a type that the caller names. A token that calls one of them reaches more than its
  words say. The guide says what each does, and a test of the stock server fails for a hosted type that is not placed.
- **A flow that is called sends its end to the actor that the caller names.** So a host of it that is limited needs
  `calls=` for the types that ask. Without it the run ends, and the turn that sends the end fails with the reason.
- **A stop or a delete of an own actor takes its children along**, of every type, and theirs.
- **The limit is per type and not per key.** Two programs that call one flow can read and cancel each other's runs, when
  they know the key.
- A test in `crates/cicada` asks every described route with a limited token, so a new route for workers fails there
  until it has a rule.
- **A token in a variable of the stock server cannot have a space** any more: what follows it is read as a word.
- An older node does not start on a line with words. An older stock server takes them for a part of the token, and
  answers `401`.
- A shell without quotes around the variable drops the words, so the start log counts the limited tokens.
- `cicada-axum` tells a flow and a container job by their contract, with a check in `cicada-core` that the flow and the
  container routes share.
- A client takes a `403` of a flow route as a refusal, and shows its reason, when `GET /flows/types` answers at the same
  address, as every `worker` token may ask that. Else it is a path without a route, as before.

## Not chosen

- Patterns in `calls=`: they invite `cicada.*`, which has the actors that forward.
- `403` for a report with a forbidden effect: both workers give such a turn up, and the handler would run again.
- To save the failure in the same call: the worker would then log nothing.
- A variable of its own for the limits: an older server ignores it, and the token is then not limited.
- A limit by key, for `read` tokens, or by user: no one asked for them yet.

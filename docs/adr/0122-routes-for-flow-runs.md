# 0122. Routes for flow runs

Date: 2026-12-25

## Status

Accepted (2026-12-25, task F02). Adds to the HTTP contract and to the token scopes of
[ADR 0087](0087-scoped-bearer-tokens-for-serve.md). No guarantee, stored format or schema changes. Amended by
[ADR 0125](0125-one-openapi-document-per-node.md) (2026-12-26): the routes have no document of their own any more,
`docs/openapi-flows.json` is gone, and a described route of a host needs the scope it states. Amended by
[ADR 0126](0126-a-read-scope-and-names-on-tokens.md) (2026-12-26): a `read` token reads a run too. Amended by
[ADR 0133](0133-why-a-flow-run-is-stuck.md) (2026-12-26): the read gives the input and the steps when asked, also to a
`worker` token, and `retry` also moves a stuck run on.

## Context

The HTTP API knows actors and messages, not flows. To start a run a caller built the first state of a flow itself and
sent `Continue`; to read a result it had to know the fields of that state. A client in another language would copy both.
And `GET /actors/{type}/{key}` needs the scope `operator`, so a program with a `worker` token could start a run and not
learn how it ended.

## Decision

- **Five routes**, `PUT` and `GET /flows/{type}/{key}` and `POST …/signals`, `…/cancel` and `…/retry`, work for every
  registered type whose contract is a flow's: it takes a `Continue`, and its state has an `input` and a `journal`. Any
  other type is a `404`. No node needs the Rust type.
- **They are in `cicada-actors`**, behind the feature `http`, as only that crate knows the state of a flow. Their bodies
  are in `cicada::api::flows`, for the client and the command line. `docs/openapi-flows.json` describes them.
- **`App::routes`** merges them, and routes of the host's own, before the token check. `App::http` merges after it, so
  the routes would be open on a node with tokens.
- **All five take a `worker` token.** Such a token can already create any actor, send it any message, and lease its turns
  with their state (ADR 0040, ADR 0087). So to start, signal, cancel and retry a run gives it nothing new, and the read
  shows less than a lease does. A route of the host's own that is merged there needs `operator`, whatever its path is.
  `GET /actors/{type}/{key}` stays with `operator`: it opens the state of every actor.
- **A start** checks the whole first state as every create is checked (ADR 0026): a misfit is a `422`, and nothing is
  created. The create and the `Continue` are two commits. A start on a run that exists therefore sends the `Continue`
  when no turn has begun the run and no message is there that will; else it sends nothing. So a repeat finishes a start
  that was cut off, and does not set back the attempts of a step.
- **A wait** of at most 60 s polls as every wait does, from 50 ms up to 1 s, and holds nothing of the store between two
  reads. It ends with the run, the time, the node's stop or the client's connection. An end by time or stop is a `200`
  with the run as it is, not an error.
- **`retries`** in the answer of a retry and in the query of a read tells the new end from the old failure.
- **`409 flow-run-conflict`** answers a signal to a run that has ended and a retry that the flow would refuse, with the
  reason. The type is in the document of these routes only.

## Consequences

- `FlowHandle` reads a run through the routes when the server has them, so all of it works with a `worker` token. Else
  it reads the actor, as before.
- The commands `run`, `get run`, `signal run`, `cancel run` and `retry run` call the routes. A host's own command named
  `run` or `signal` is refused from now on, as the name of a built-in command.
- A caller sees neither the journal nor the input; they stay in `GET /actors/{type}/{key}`.
- Two starts at the same moment can both send a `Continue`. The flow takes the second as a public `Continue`, which runs
  no step twice.
- The routes read at most 1 MiB of a body, whatever `--max-body` says, as they are built without the settings of
  `serve`.

## Not chosen

- The routes in `cicada-axum`: the HTTP layer would know the state of a flow.
- A check that the host puts on its own router: who forgets it has open routes and no sign of it.
- `operator` for the read alone: a worker could start a run and not learn how it ended.
- An error status when a wait is over: proxies and clients would repeat the request as a failure.

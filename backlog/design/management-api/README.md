# The full management API

Status: agreed by the owner on 2026-12-26, with the recommendations below. Steps 1 to 7 are the tasks M01 to M23 of
`backlog/tasks.json`; steps 8 and 9 wait until someone needs them. Nothing here is built or measured. It compares with 0.41.0. Three
reviewers checked it against the code, and what they found is worked in.

The goal: a UI, a script or the command line can see and do over HTTP everything an operator needs, and the TypeScript
client gets all of it from the same document.

| File | What |
| --- | --- |
| [openapi.json](openapi.json) | The whole target API as OpenAPI 3.1. `x-cicada-status` marks each operation `new`, `changed`, `scope` (only its token changes) or `same` |
| [node.md](node.md) | Tokens, scopes, the merged document, `GET /node`, drain, browsers |
| [actors.md](actors.md) | Actors, messages, outcomes, types, stats, projections |
| [flows.md](flows.md) | Flow runs, and why the ready-made actors get no routes |
| [containers.md](containers.md) | Logs, files, orphans, agent runs, the stock server's store |

The four notes say how each route is built on the code as it is, what it costs and how it fails.

## One document, one chain

```text
Rust routes ──aide──▶ docs/openapi.json ──openapi-typescript──▶ wire.gen.ts ──▶ methods of the client
```

This is the chain of today, with two changes:

- **One document.** `docs/openapi.json` holds every route, those of flows, containers and agent runs too. `openapi-flows.json`
  goes. A node serves at `GET /openapi.json` the routes that it has.
- **Routes stay with their subject** (ADR 0122). Each crate hands over its router together with its document, and
  `cicada-axum` merges them. `App::new().routes(flow_routes)` stays the same line.

The `openapi.json` in this folder is the design. Once a route is built, the generated document is the truth, and this
folder is deleted when the last task lands.

OpenAPI cannot type the events of a stream. The client reads the four streams by hand, as it does `/changes` today.

## What is new

| Subject | Routes |
| --- | --- |
| Workers | `GET /workers/{worker}` |
| Node | `GET /node`, `GET /openapi.json` (described at last), `POST /nodes/{node}/drain`, `…/resume` |
| Actors | `POST /actors/bulk-pause`, `/bulk-resume`, `/bulk-delete`, `PUT /actors/{type}/{key}/state` |
| Types | `POST /types/{name}/pause`, `…/resume` |
| Failures | `POST /messages/bulk-dismiss` |
| Flow runs | `GET /flows`, `/flows/stats`, `/flows/types`, `POST /flows/bulk-cancel`, `/bulk-retry` |
| Containers | `GET /containers`, `/containers/{type}/{key}` with `/log`, `/log/stream`, `/files`, `/files/content`; `GET` and `DELETE` of `/container-orphans` |
| Agent runs | `GET /agent-runs`, `/agent-runs/{type}/{key}`, `/agent-types`. The transcript's route comes into the document |

What the existing routes gain:

- **`GET /outcomes`**: whether a failure was retried or dismissed, which node ran it and when it began. Filters `handled`,
  `until`, `messageType`, `correlationId` and `errorContains`. Bulk retry takes the same filters.
- **`GET /flows/{type}/{key}`**: why a run is stuck, whether a turn runs now, when the next is due, and on
  request its input and its steps.
- **`GET /stats`**: counts per type, and `paused`, `running`, `due` and `openFailed`.
- **`GET /actors`**: a filter `paused`. **`GET /messages`**: filters, and `overdue`. **`GET /nodes`**: settings and drain.
- **`GET /workers`**: what each worker is: label, host, runtime, versions and concurrency. `GET /outcomes?node=` lists what one did.

## Rules for every route

- **Scopes.** `read` is new and reaches every `GET`. `worker` and `operator` stay. A token may have more than one scope: a
  program that starts work and follows it takes `read,worker`.
- **Names.** A token may have a name, and each operator write logs one line with it. There is no stored audit table.
- **Bulk.** `POST /<collection>/bulk-<verb>` takes ids or a filter, at most 1000 per call, and answers `{affected, more}`.
- **Lists** that page take `cursor` and `limit` and answer `{items, next}`. A page can be short while `next` is set. Short lists,
  such as types and nodes, answer `{items}`. Flow runs, containers and agent runs take the same filters.
- **Live data** is Server-Sent Events, read with `fetch` and the bearer header. A failed attempt sends no hint, so a page that
  shows stuck runs or failures also polls.

## The TypeScript client

The methods of today stay. New ones are grouped by subject:

```ts
const cicada = new Cicada(url, { token });

for await (const run of cicada.flows.list({ type: ["scan", "fix"], status: ["failed"] })) show(run);
const { total } = await cicada.flows.stats({ type: ["scan", "fix"] });
await cicada.flows.retry({ prefix: "scan/", endedSince: "2026-12-26T00:00:00Z" });

for await (const line of cicada.containers.followLog("cicada.container/build-7")) print(line.text);
```

Checked on 2026-12-26 with the pinned generator and compiler of `typescript/`: the types are generated from this
`openapi.json`, a sketch of these methods compiles on them, and a wrong status is a compile error. The client of 0.41.0
compiles on them but for `src/worker/leases.ts`, whose two parsers must learn the new fields `paused` and `about`.

## In which order

Each step is useful alone. The first needs no change of a node.

| Step | What | Size | Needs |
| --- | --- | --- | --- |
| 1 | TypeScript methods for the 18 routes that have none; workers in the command line and the terminal UI | small | – |
| 2 | The merged document, the scope `read`, token names, `GET /node` with the settings of each node | medium | – |
| 3 | The list of flow runs: flows found by contract, filters, counts, types | large | 2 |
| 4 | One flow run: steps, stuck runs and their retry, bulk cancel and retry; since when a request waits in a pool | large | 3 |
| 5 | What each worker is, and one worker with its turns; failures: retried, dismissed, filters, stats per type, paused actors | large | 2 |
| 6 | Container logs and files, and an output store in the stock server | large | 3 |
| 7 | Pause a type, bulk pause and delete, replace a state | medium | 5 |
| 8 | Agent runs; drain; allowed origins; orphans: four separate tasks | medium | 2, agent runs 6 |
| 9 | Attempts and duration of each step, which changes the flow journal in both engines | medium | 4 |

A step adds its TypeScript methods, its commands and its guide text. SQL migrations take the next free number when they
are built; the numbers in the notes are only an order. Steps 2, 5, 7 and 8 have migrations.

## What the owner decided

All five as recommended, on 2026-12-26: yes to 1 to 4, and steps 8 and 9 wait.

1. **Two decisions that touch guarantees or their spirit.** Pausing a type changes S8. Replacing a state lets an operator
   write what only a turn could write. Each needs an ADR.
2. **The flow list always covers every flow.** `FlowRuns::of` and `CICADA_FLOWS` go, which breaks hosts that use them.
   Each turn of a run then also writes a row of the list.
3. **The stock server's image keeps logs on disk by default**, up to 64 MiB per job for 30 days.
4. **`read` opens every state, message, log and file**, secrets in them too. It is for operators' dashboards, not guests. A
   `worker` token also opens a container job and its log when it knows the key.
5. **Steps 8 and 9 are not built now**, until someone needs them. The stock server hosts no agent runs,
   and SIGTERM already drains a node.

## Left out on purpose

A web console here (ADR 0011), forced release of a lease (ADR 0015), changing labels, pin or parent, accounts and OAuth,
tokens per type, a stored audit table, a metrics route, a history of each attempt, and routes for the ready-made actors.
The notes give the reasons.

**Not a management question, but close:** a container of a TypeScript flow cannot get files, mounts or secrets on the
stock server. The Factory project needs that most. It is a design of its own.

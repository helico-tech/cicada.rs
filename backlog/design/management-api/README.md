# The management API: what is held

Status: agreed by the owner on 2026-12-26. Most of it is built, in the tasks M01 to M23 of `backlog/tasks.json`. This
folder keeps only the parts that wait until someone needs them. Nothing here is served by any release or measured.

| Held | Routes | Note | Size |
| --- | --- | --- | --- |
| Agent runs | `GET /agent-runs`, `/agent-runs/{type}/{key}`, `/agent-types`; the transcript's route comes into the document | [containers.md](containers.md) | medium |
| Drain of a node | `POST /nodes/{node}/drain`, `…/resume` | [node.md](node.md) | medium |
| Allowed origins, so that a page can call a node | none: a setting of `serve` and `dev` | [node.md](node.md) | small |
| Orphans: containers without their actor | `GET /container-orphans`, `DELETE /container-orphans/{name}` | [containers.md](containers.md) | medium |
| Attempts and duration of each step | none: fields of `GET /flows/{type}/{key}` | [flows.md](flows.md) | medium |

They are five separate tasks, and none needs another. [openapi.json](openapi.json) has the eight operations as OpenAPI
3.1 with their schemas. A part that is built leaves this folder.

**What was built** is in [docs/openapi.json](../../../docs/openapi.json), [the guide](../../../docs/guide/http.md) and
the [ADRs](../../../docs/adr/README.md) 0125 to 0144. The whole design, with the reasons for what was left out, is in
the git history of this folder: `git show f9128454:backlog/design/management-api/README.md`.

## Rules for every route

- **Scopes.** A route that reads needs `read`, one that changes something here `operator`. The scope stands in the
  description of the route, where the token check reads it
  ([ADR 0125](../../../docs/adr/0125-one-openapi-document-per-node.md)).
- **Lists** that page take `cursor` and `limit` and answer `{items, next}`; short lists answer `{items}`. The list of agent
  runs takes the filters of `GET /flows`.
- **Routes stay with their subject.** Each crate hands over its router with its document, as an `ApiRoutes`.
- **A route is done** with its TypeScript method, its command and its guide text.

## What the owner decided

On 2026-12-26: these parts are not built now, until someone needs them. The stock server hosts no agent runs, and
SIGTERM already drains a node. `read` opens every state, message, log and file, secrets in them too: it is for
operators' dashboards, not guests.

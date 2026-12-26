# 0127. What a node is

Date: 2026-12-26

## Status

Accepted (2026-12-26, task M05). Amends [ADR 0048](0048-node-details.md): a node row holds the settings too. Adds to
[ADR 0125](0125-one-openapi-document-per-node.md) and [ADR 0126](0126-a-read-scope-and-names-on-tokens.md). No
guarantee changes.

## Context

A client could not ask a node what it is: which optional routes it has, whether it runs as `dev`, and what the client's
own token may do. It had to try a route and read the refusal. Nobody could see over HTTP how long outcomes are kept, how
full a node is, or whether the claim limit is the same on every node, which the operations guide asks for.

## Decision

- **`GET /node` (`getServingNode`) is the node that answers.** It gives the id, the state, both versions, the label,
  whether the node replaces contracts as `dev` does, the names of its projections, the body limit, the settings and the
  caller. A `read` or a `worker` token reaches it.
- **It never reads the store**, so it answers during a store outage. `GET /health` stays the readiness check.
- **`operations` holds the `operationId` of every operation in the node's own OpenAPI document**, sorted, also those that
  the caller's token does not reach. So a client looks for an id, and needs no second list of features.
- **`caller` says who asks**: `auth` is `tokens`, `open` for a node without auth, whose callers have the scope
  `operator`, or `host`. With `host` the node knows nobody, so the scopes are empty. A host with a login of its own may
  put a `CallerView` in the extensions of the request, and the route answers that.
- **The settings are a small fixed list**: the kind of store, the concurrency, the lease, the heartbeat interval, the
  default turn limit, the claim limit, the retention of outcomes and the grace period at a stop. They are those that
  explain what an operator sees. No path, address or secret is among them.
- **Every heartbeat writes the settings** to the new nullable column `nodes.settings` (migration 19; `TEXT` on SQLite,
  `jsonb` on PostgreSQL), and `GET /nodes` and `GET /nodes/{node}` show them. A row that an older node wrote has none.
  The column is for display, so a value in a form that this version does not read counts as none, and hides no node.

## Consequences

- Migration 19 is additive. A running node of schema 18 keeps working, and a binary of schema 18 refuses the migrated
  database, as after every migration.
- Behind a load balancer two calls of `GET /node` may reach two nodes. To compare nodes, read `GET /nodes`.
- `NodeInfo`, `NodeView` and `ApiConfig` have a new public field, which breaks code that builds one field by field.
- A new setting in the list needs a default when it is read, or the rows of nodes of the version before show no
  settings.

## Not chosen

- The settings in `GET /health`: a health check is open, and probes read only its status.
- Only the operations that the caller's token reaches: the document has the scopes, and the caller's are next to it.
- A list of features by name: it would say again what the operations say.
- `draining`: a node cannot drain yet.

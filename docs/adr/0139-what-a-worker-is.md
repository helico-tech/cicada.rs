# 0139. What a worker says about itself

Date: 2026-12-27

## Status

Accepted (2026-12-27, task M14). Builds on [ADR 0084](0084-a-worker-list-from-lease-requests.md), whose sentence "the
lease request does not change" it replaces, and follows [ADR 0127](0127-what-a-node-is.md) for nodes. The database moves
to version 27. No guarantee changes.

## Context

The list of workers has an id, the types and the times. Of a fleet with random ids nobody can tell which machine a row
is, whether it runs Rust or TypeScript, which release it is on, or whether three running turns fill it. One worker with
its turns took two requests, of which one was a listing.

## Decision

- **`POST /leases` takes an optional `about`**: `label`, `hostname`, `runtime` with its version, `clientVersion` (the
  Cicada package), `appVersion` and `concurrency`. Every field is optional, and a worker that leaves `about` out runs as
  before.
- **It is for display.** Nothing proves it, and no lease, pin or placement reads it. An unknown field, a text over its
  bound, a NUL or a concurrency of 0 answers `400`, as anywhere in a lease body. An answer and a stored row are read
  leniently.
- **The Rust and the TypeScript worker fill it in.** The label and the version of the application are options of both.
  The TypeScript worker says `node 26.15.1` or `bun 1.5.0`, the Rust worker `rust`. An `App` worker over HTTP takes its
  label from `--node-label`, `CICADA_NODE_LABEL` or the host's `NodeConfig`, as a node does, and its version from
  `App::version`.
- **It is stored with the worker's row**, in the nullable column `workers.about`, in the same write of at most once per
  10 s. Each write replaces it, also by nothing.
- **`GET /workers/{worker}`** gives a worker of the list with its running turns, in the form of `GET /nodes/{node}`, and
  `404` with the problem `no-such-worker` for one that is not in the list.
- **`TurnSource` gets `lease_turns_about`**, whose default drops `about` and calls `lease_turns`. So a source that wraps
  another keeps compiling and running, and only the list says less. In TypeScript it is the last, optional parameter of
  `TurnSource.lease`.

## Options not taken

- A route of its own to register a worker: one more call to build and to retry, for data that only a list shows.
- HTTP headers in place of a field: they pass an older node, but no schema describes them.
- Leaving a bad value out in place of refusing it: a worker in another language would never learn of its mistake.

## Consequences

- A node before 0.42.0 refuses a body with `about`, as it does any field that it does not know. Every worker of this
  version sends it, so the nodes go first.
- Host names of workers are readable with a `read` token.
- A version-26 binary refuses the migrated database at its start. A running one goes on, and writes workers that say
  nothing.

# 0087. Scoped bearer tokens for serve

Date: 2026-11-29

## Status

Accepted for `server-token-scopes`. Adds to [ADR 0042](0042-app-workers-over-http.md) (a client token still never
protects a server: `serve --token` stays refused) and [ADR 0040](0040-remote-turns-over-http.md) (the host's
authentication must cover `/leases`; `serve` can now give it). No guarantee changes; two problem types are added to
`cicada::api::problem_types`. Amended by [ADR 0125](0125-one-openapi-document-per-node.md) (2026-12-26): each route
states its scope next to its description and the check reads it from there, so the public route table is gone.
Amended by [ADR 0126](0126-a-read-scope-and-names-on-tokens.md) (2026-12-26): a third scope, `read`, several scopes and
a name on a token, and `HEAD` needs what `GET` needs. Amended by
[ADR 0146](0146-a-worker-token-limited-to-actor-types.md) (2026-12-27): a `worker` token may be limited to actor types.

## Context

`serve` has no authentication of its own; a host adds a layer with `App::http`. A worker over HTTP needs the lease
routes and type registration, and with `http-actor-system` also create, send and watch. Factory runs such workers on
VMs outside its own network: their token must reach those routes and nothing else, such as the delete routes. The
worker and the operator commands already send `Authorization: Bearer` from `--token` or `CICADA_TOKEN`.

## Decision

- `serve --tokens-file PATH` (`CICADA_TOKENS_FILE`) turns the check on. Each line of the file is
  `<scope> sha256:<hex>`, the SHA-256 of the token in 64 hex digits of either case; the prefix keeps a pasted plain
  token from passing for a hash. Blank lines and lines starting with `#` are skipped. A missing,
  unreadable or malformed file, an unknown scope, a repeated hash or a file without tokens fails `serve` with exit
  code 2 before the store opens; an error names the line, never its text. The file is read once; a restart applies a
  change.
- Tokens are random and high-entropy (the docs say 32 random bytes, e.g. `openssl rand -hex 32`), so a fast unsalted
  hash suffices. The server hashes the presented token and compares the digest with every stored one in constant
  time, without stopping at a match. A presented token under 32 characters is refused with `401`, so a weak token
  never works even if its hash is listed. Hashes of strong random tokens are what make the file safe to keep: the
  unsalted SHA-256 of a weak token can be cracked offline.
- Two scopes. `worker` reaches exactly: `GET /types`, `GET` and `PUT /types/{name}`, `POST /leases`,
  `/leases/renew`, `/leases/release` and `/leases/complete`, `PUT /actors/{type}/{key}` (create),
  `POST /actors/{type}/{key}/messages` (send) and `PUT /watches` (watch). `operator` reaches every route. `GET` and
  `HEAD` on `/health` of the API and on `App`'s `/ready` stay open. A route not in the worker list needs
  `operator`, so a new route is closed to workers until a change adds it.
- A worker token has the trusted write authority ADR 0040 gives workers. It can lease turns of any registered type,
  which reads their state and messages and commits new state and sends; register a contract; and create and send to
  any type, the ready-made actors included, so it starts containers if the server hosts the container actor. The
  scope keeps workers off the admin and read routes (delete, cancel, purge, the listings and `/changes`), not off the
  data. Limiting a token to some types is a later change.
- The check matches on the method together with the matched route template, after any prefix under which a host
  nests the API. A request that matches no route (the fallback, a 404) needs `operator`, so the check fails closed.
- No token, two `Authorization` headers, a header whose scheme is not `Bearer` (case-insensitive), a token under 32
  characters or an unknown token is `401` with problem type
  `urn:cicada:problem:unauthorized` and `WWW-Authenticate: Bearer realm="cicada"`. A known token whose scope lacks
  the route is `403` with `urn:cicada:problem:forbidden`, whose detail names the scope needed. Both are
  problem+json with the request's path as `instance`; neither the detail nor a log line holds the header or the
  token.
- Without a tokens file `serve` is open as today, for hosts with their own layer. At start it logs whether the check
  is on and how many tokens of each scope it has; without it, a warning when the listen address is not loopback.
- The check wraps the API router before the functions of `App::http` run. A host's layers wrap outside it and run
  first; routes a host merges are not covered by it.

## Consequences

- A worker's token reaches the data of every registered type through leases, create and send, and can register a
  contract for a new type name. It cannot delete, cancel, purge, list or read `/changes`. A leaked worker token is a
  leaked worker: on a server that hosts the container actor it runs containers on the Docker host.
- An operator rotates a token by listing both hashes, restarting the servers, moving the clients, removing the old
  hash and restarting again.
- A host that keeps its own bearer layer and also sets a tokens file needs both to accept the one `Authorization`
  header; the docs advise one or the other.
- A change that gives workers a new route adds it to the worker list in the same change.
- OAuth, mTLS, user accounts, token expiry and reloading the file without a restart stay out.

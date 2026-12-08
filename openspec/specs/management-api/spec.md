# management-api Specification

## Purpose
The HTTP API comes as two routers, one that only reads and one that can change too, and
publishes an OpenAPI document that describes its routes.

## Requirements

### Requirement: Two routers separate reading from changing

The library SHALL offer a router with every route and a router with only the routes that read. Both SHALL be axum
routers that the host mounts and wraps in its own authentication.

#### Scenario: A write on the read router

- **WHEN** a client sends `PUT`, `POST` or `DELETE` to a route of the read router
- **THEN** the answer is `405` and nothing changes

### Requirement: The API publishes an OpenAPI document

Each router SHALL serve an OpenAPI 3.1 document of its own routes at `GET /openapi.json`. A copy of the full document
SHALL be committed, and a test SHALL fail when it differs from the routes.

#### Scenario: The document describes every error

- **WHEN** a client reads an operation in the document
- **THEN** it has an operation id and describes errors as `application/problem+json`

#### Scenario: A route changes

- **WHEN** a route or wire type changes and the committed copy does not
- **THEN** the test fails

### Requirement: A host lists actors with their state

ActorSystem SHALL offer list_actors_with_state returning Page<ActorSnapshot>. ActorClient SHALL offer the same
method returning PageView<ActorView> through GET /actors/states, served by both HTTP routers. Rows SHALL reuse the
complete single-actor snapshot and HTTP view without actor-type decoding. Existing list_actors and GET /actors SHALL
remain address-only and unchanged.

#### Scenario: A page holds complete stored snapshots

- **GIVEN** a/1 has state at version 2, a/2 is paused, and a/3 is a child of a/1
- **WHEN** a host lists actors with state under a/ with no intervening writes
- **THEN** the three rows are ordered by address and each equals the result of reading that actor separately
- **AND** the HTTP rows include address, type, state, version, createdAt, paused and parent, with null parent for
  independent actors; Rust snapshots have the corresponding fields except type, which is part of their address

#### Scenario: A node need not host the actor type

- **WHEN** a node that does not host the listed actor types serves their state listing
- **THEN** it returns their stored JSON and metadata without decoding them through an actor or checking a schema

#### Scenario: Both routers expose the read

- **WHEN** GET /actors/states is sent through either actor_api or actor_api_read
- **THEN** it returns the state page with the host's enclosing layers applied as for other reads

#### Scenario: The address listing stays compatible

- **WHEN** an existing client calls list_actors or GET /actors
- **THEN** it receives the same address-only page and cursors, and the listActors OpenAPI operation has no response union

#### Scenario: The fixed route does not hide the states actor type

- **WHEN** GET /actors/states and GET /actors/states/one are requested
- **THEN** the first lists actor states and the second reads the actor at states/one

#### Scenario: The generated contract and client describe the new route

- **WHEN** a client reads either router's OpenAPI document
- **THEN** GET /actors/states has operationId listActorStates, the listing query parameters and ActorViewPage response,
  and its errors are application/problem+json
- **AND** the typed client's new method uses this route with no per-item fallback against an older server

### Requirement: State pages reuse address keyset paging

State listings SHALL reuse the address listing's order, literal canonical-address prefix and keyset cursors, with
no new cursor format or validation. Core SHALL reject zero without a new upper cap; HTTP limits SHALL be 1..1000, default 100; next SHALL exist only with
a lookahead row. The HTTP query parser SHALL retain existing listing rules and reject invalid limits with 400.

#### Scenario: Pages have the same boundaries as address-only pages

- **GIVEN** three actors under a/ and no concurrent changes
- **WHEN** both listing forms are read with limit 2 and then their returned next cursor
- **THEN** both first pages name the same two addresses and have the same next cursor
- **AND** both second pages name the third address and have next null

#### Scenario: No matching rows

- **WHEN** the prefix matches no actors or the cursor lies beyond the final matching address
- **THEN** HTTP returns 200 with {"items":[],"next":null}

#### Scenario: A cursor before the prefix

- **WHEN** a cursor sorts before the requested prefix
- **THEN** listing starts at the prefix, matching the address-only listing

#### Scenario: Prefixes are literal address prefixes

- **GIVEN** actors under a/ and ab/ and keys whose canonical addresses contain percent signs and underscores
- **WHEN** their literal prefixes are listed, including an empty prefix
- **THEN** matching is identical to the address-only listing with no wildcard expansion
- **AND** prefix a matches both types while a/ matches only the a type

#### Scenario: Core keeps its existing limit rules

- **WHEN** list_actors_with_state is called directly with limit 0 or 1001
- **THEN** zero is refused as for list_actors, while 1001 is accepted with no HTTP-sized cap added to core

#### Scenario: Limits and duplicate query values follow existing listings

- **WHEN** limit is absent, 1, 1000, 0, 1001, negative or nonnumeric
- **THEN** absence selects 100, 1 and 1000 are accepted, and the others return 400
- **AND** limit=1&limit=2 selects 1, unknown query keys are ignored and an empty cursor is treated as absent

### Requirement: Each state page is one committed store read

A state-page read attempt SHALL use one actor SELECT in a SQL read transaction, or one memory-store lock, without
per-actor reads. Rows SHALL share one committed read snapshot, each state paired with its version. Existing store
retries remain permitted. There SHALL be no snapshot across pages; version retains its meaning of state writes in
one actor life, not a global change sequence.

#### Scenario: A running handler has not committed

- **WHEN** a page is read while a handler has changed its local state but has not committed
- **THEN** the row holds the preceding committed state and version
- **AND** a page read after its successful commit sees the committed state and version together

#### Scenario: A turn changes multiple listed rows atomically

- **WHEN** a turn commits its own new state and creates a child while a state page containing both addresses is read
- **THEN** the page observes the committed effects together or neither, never a mix of per-row reads across that commit

#### Scenario: Writes between pages

- **WHEN** an actor is inserted before the first page's cursor, an unvisited actor is deleted, and another unvisited
  actor's state is committed before the next page is read
- **THEN** the next page misses the earlier insertion, omits the deletion and shows the later committed version
- **AND** deleting and recreating an actor does not turn its state version into a durable identity or global watermark

### Requirement: State listing preserves existing read and error rules

State listings SHALL preserve existing read/error rules: no new depth check, truncation or byte cap, including for
legacy values (ADR 0029). A malformed fetched record, including decoded lookahead, SHALL fail the whole page. HTTP
SHALL map corrupt data to 500 and store unavailability to 503. Current 64-level states SHALL fit in the 67-level page.

#### Scenario: A legacy deep state remains readable

- **GIVEN** a 100-level state was stored before the write-depth limit
- **WHEN** it is listed with state
- **THEN** it is returned as stored without a new depth error or truncation
- **AND** the guide warns that still deeper legacy values may exceed a client's parser limit for the entire page

#### Scenario: A bad row or unavailable store fails the page

- **WHEN** a fetched row cannot be decoded by the store or the store is unavailable
- **THEN** no partial page is returned, and HTTP answers the existing 500 or 503 problem response respectively

#### Scenario: A maximum-depth current state fits the view

- **WHEN** a stored 64-level state is listed over HTTP and read by the typed client
- **THEN** it survives round-trip in the 67-level page without changing its value

### Requirement: The OpenAPI document describes the token check

The OpenAPI document SHALL declare a bearer security scheme and give every operation the scope it needs from the same
route table that `serve`'s token check uses: `worker` for the routes a worker needs, `operator` for the others, none
for the open routes. Every operation that needs a token SHALL describe the answer 401, and every operation that needs
`operator` also 403, as `application/problem+json`.

#### Scenario: A client generated from the document knows the token

- **WHEN** a client reads the operation `POST /leases` in the document
- **THEN** its security names the scheme `bearer` with the scope `worker`, and it describes 401 as a problem and no 403

#### Scenario: An operator route describes both refusals

- **WHEN** a client reads the operation `DELETE /actors/{type}/{key}` in the document
- **THEN** its security names the scheme `bearer` with the scope `operator`, and it describes 401 and 403 as problems

#### Scenario: The document and the check use one table

- **WHEN** a route is added to the routes a worker token reaches
- **THEN** the token check of `serve` and the document both change, and the committed document is out of date until it
  is rewritten

#### Scenario: The health check is open

- **WHEN** a client reads `GET /health` in the document
- **THEN** its security is empty and it describes no 401 or 403

### Requirement: The OpenAPI document lists the problem types

The `type` of the `Problem` schema SHALL list every problem type the API returns as examples, without an enum.

#### Scenario: A new problem type does not break an older client

- **WHEN** a later version adds a problem type
- **THEN** the document adds it to the examples of `Problem.type`, and a client generated from an older document still
  decodes the problem

### Requirement: A client waits for an actor's state

`ActorClient::wait_state(r, every, until)` SHALL read the state of `r`, call `until` with it, and return `Some` of the
first value `until` gives, reading again every `every` until then. It SHALL return `None` when the actor does not exist
at a read. It SHALL ask again after `every` on a transport error that is not a request-building error and on `408`, `429`,
`502`, `503` or `504`, and SHALL return any other error at once. An `every` of zero SHALL be refused before any request.

#### Scenario: The state reaches the wanted value

- **WHEN** a caller waits for a counter to reach 2 and two sends raise it from 0
- **THEN** the call returns `Some` of the value its closure gave for the state with 2

#### Scenario: The actor does not exist

- **WHEN** a caller waits on an address with no actor, or the actor is deleted between two reads
- **THEN** the call returns `None`

#### Scenario: A node that does not answer for a while

- **WHEN** the server answers `503`, then the response of the next read breaks off, and then it gives the state
- **THEN** the call reads again after `every` each time and returns the closure's value

#### Scenario: Other errors end the wait

- **WHEN** the state does not decode as the type asked, the server answers `500`, or the base URL is not http or
  https
- **THEN** the call returns that error without reading again

#### Scenario: A zero interval

- **WHEN** a caller passes an `every` of zero
- **THEN** the call returns an `Invalid` error and sends no request

### Requirement: Actor views carry the time of the last turn

`ActorSnapshot` SHALL carry `last_turn_at`, and `ActorView` SHALL carry it as `lastTurnAt`, an instant in UTC, as its
last field, always written and `null` when the actor has none. `ActorSystem::get_actor`,
`ActorSystem::list_actors_with_state`, `GET /actors/{type}/{key}`, `GET /actors/states` and the matching
`ActorClient` methods SHALL return it. `GET /actors` SHALL stay address-only. A view without `lastTurnAt` SHALL read
as having none.

#### Scenario: Before and after the first turn

- **WHEN** an actor is read before any turn of it committed, and again after a turn committed at store time T
- **THEN** `lastTurnAt` is `null` first and T then, and the actor's row in `GET /actors/states` says the same

#### Scenario: A turn of a worker over HTTP

- **WHEN** a worker over HTTP completes a leased turn through `POST /leases/complete`, committed at T
- **THEN** the actor's `lastTurnAt` is T
- **AND** a turn given back through `POST /leases/release` leaves it as it was

#### Scenario: An older server

- **WHEN** a client reads an actor view from a server that does not write `lastTurnAt`
- **THEN** it decodes the view, with no last turn time

#### Scenario: The OpenAPI document

- **WHEN** a client reads the `ActorView` schema of either router's document
- **THEN** it has the optional, nullable `lastTurnAt`

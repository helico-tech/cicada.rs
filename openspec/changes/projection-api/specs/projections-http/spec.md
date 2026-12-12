## ADDED Requirements

### Requirement: The rows of a declared projection over HTTP

Both routers SHALL serve `GET /projections`, `GET /projections/{name}`, `GET /projections/{name}/schema` and
`GET /projections/{name}/changes` for the projections the serving node declares, and 404 for any other name.

#### Scenario: Filtered rows

- **WHEN** a client asks `GET /projections/code-findings?repo=monorepo&limit=2` over five matching rows
- **THEN** the answer holds two items with `source`, `key`, `ord` and `row`, the `version`, `complete` and a `next`
  cursor

#### Scenario: A name that is no filter

- **WHEN** a query holds `colour=red` and the projection declares only `repo` and `state`
- **THEN** the answer is 400 and names `repo` and `state`

#### Scenario: The row's schema

- **WHEN** a client asks `GET /projections/code-findings/schema`
- **THEN** the answer is the JSON Schema of the projection's row

#### Scenario: The list

- **WHEN** a client asks `GET /projections`
- **THEN** each declared projection is listed with its version, filters, sources, state, behind and failing

### Requirement: Hints after the rows changed

`GET /projections/{name}/changes` SHALL stream `resync` first, then `changed` with the source's address only after
that source's rows were replaced or removed with it, and `resync` after a completion or a resync of the actor feed,
without `id` or replay.

#### Scenario: A change after the write

- **WHEN** a source actor commits a new state and the node's runner replaces its rows
- **THEN** the stream sends `changed` with that address, and a read after it holds the new rows

#### Scenario: A deleted source

- **WHEN** a source actor is deleted
- **THEN** the stream sends `changed` with its address, and a read after it holds none of its rows

#### Scenario: A stale result

- **WHEN** the runner's write answers `Stale`
- **THEN** the stream sends nothing for it, and sends `changed` after the newer state's write

### Requirement: The projections on the command line

`cicada get projections` SHALL list the server's projections with their version, state, behind and failing, and
`cicada get rows` SHALL print a page of one projection's rows with filters, a limit, a cursor and the descending
order.

#### Scenario: Rows from the command line

- **WHEN** an operator runs `cicada get rows code-findings --filter repo=monorepo --limit 20`
- **THEN** it prints up to 20 rows and the cursor of the next page

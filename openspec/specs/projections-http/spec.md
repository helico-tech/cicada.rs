# projections-http Specification

## Purpose
A node serves the projections it declares over HTTP, in the client and on the command line (ADR 0102): the list with
each one's served version and status, a page of rows filtered and ordered as declared, and the row's schema; a cursor
belongs to one version, and a newer version answers `409`.

## Requirements

### Requirement: The rows of a declared projection over HTTP

Both routers SHALL serve `GET /projections`, `GET /projections/{name}` and `GET /projections/{name}/schema` for the
projections the serving node declares, and 404 for any other name.

#### Scenario: Filtered rows

- **WHEN** a client asks `GET /projections/code-findings?filter=repo=monorepo&limit=2` over five matching rows
- **THEN** the answer holds two items with `source`, `key`, `ord` and `row`, the `version`, `complete` and a `next`
  cursor

#### Scenario: A field that is no filter

- **WHEN** a query holds `filter=colour=red` and the projection declares only `repo` and `state`
- **THEN** the answer is 400 and names `repo` and `state`

#### Scenario: A bad order or cursor

- **WHEN** a query holds `order=sideways`, or a cursor that does not decode
- **THEN** the answer is 400

#### Scenario: A cursor of a replaced version

- **WHEN** a client asks for the next page with a cursor after a new version completed
- **THEN** the answer is 409 with the problem type `projection-version-changed`

#### Scenario: A filter without a value

- **WHEN** a client asks with `filter=repo`
- **THEN** the answer is 400

#### Scenario: The client and a missing projection

- **WHEN** the client reads the rows of a projection that the server does not declare, and then of one on a server
  without the projection routes
- **THEN** the first answers `None` and the second fails with the server's `not-found`

#### Scenario: Paging through a new version

- **WHEN** `cicada get rows NAME --all` meets a `409` on its second page
- **THEN** the command fails, saying the projection changed versions and to run it again

#### Scenario: The served version in the list

- **WHEN** a node builds version 2 while version 1 is complete
- **THEN** `GET /projections` says `version` 2, `servedVersion` 1 and `state` `building`

#### Scenario: A name the node does not declare

- **WHEN** a client asks for a projection the serving node does not declare
- **THEN** the answer is 404 with the problem type `no-such-projection`

#### Scenario: A filter the served version lacks

- **WHEN** a node declares the filter `owner` in version 2 while version 1 is complete and served, and a client asks
  with `filter=owner=x`
- **THEN** the answer is a page of version 1 without rows, whose `version` differs from the one `/schema` gives

#### Scenario: The row's schema

- **WHEN** a client asks `GET /projections/code-findings/schema`
- **THEN** the answer holds the JSON Schema of this node's row and the version it belongs to

#### Scenario: The list

- **WHEN** a client asks `GET /projections`
- **THEN** each declared projection is listed with its version, filters, sources, state, behind and failing

### Requirement: The projections on the command line

`cicada get projections` SHALL list the server's projections with their version, state, behind and failing, and
`cicada get rows` SHALL print the rows of one projection with filters, the descending order and the listings' paging.

#### Scenario: Rows from the command line

- **WHEN** an operator runs `cicada get rows code-findings --filter repo=monorepo --limit 20`
- **THEN** it prints up to 20 rows as `SOURCE KEY ORD ROW`, and with `--all` every page

### Requirement: An operator removes a projection the serving node does not declare

`DELETE /projections/{name}` SHALL remove every version of the projection and answer `200` with the count of
versions, and SHALL be refused with 409 while the serving node declares it.

#### Scenario: A projection no longer declared

- **WHEN** an operator runs `cicada delete projection old-findings` and the node does not declare it
- **THEN** its rows, source rows and versions are gone, and the command prints the count of versions removed

#### Scenario: A projection the node declares

- **WHEN** the serving node declares `code-findings` and an operator deletes it
- **THEN** the answer is 409 with the problem type `projection-declared`, and nothing is removed

#### Scenario: An unknown or malformed name

- **WHEN** no version of the name exists, or the name breaks the bounds
- **THEN** the answer is 404 with the problem type `no-such-projection`

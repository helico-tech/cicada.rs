## MODIFIED Requirements

### Requirement: A log page is one object created only if absent

`append_logs` SHALL store a page's lines, its cursor and the call's random id as one new object whose key follows from
the page before it, so writers after the same cursor write the same key. An object there with another call's id SHALL
give `Conflict`; one with this call's id SHALL count as stored. A `Conflict` SHALL store nothing. `read_logs` SHALL
find pages by listing, without reading pages outside the range; `log_end` and `append_logs` SHALL too, unless the end
the node remembers applies.

#### Scenario: Racing writers on a shared store

- **WHEN** eight appends after one cursor run at once
- **THEN** one succeeds, seven fail with `Conflict`, and `log_end` gives that one's cursor and line count

#### Scenario: A retried write that landed

- **WHEN** the object store retries a page's `Create` after a 5xx, and the first try had stored the page
- **THEN** `append_logs` succeeds with the stored line count

#### Scenario: A cursor on a fresh container

- **WHEN** `append_logs` is called with `Some(after)` for a container with nothing stored
- **THEN** it fails with `Conflict` and writes no object

## ADDED Requirements

### Requirement: An object store remembers each log's end on its node

An `ObjectOutputStore` and its clones SHALL remember in memory, for at most 1024 containers, the end of each log that
a call learned after reading the generation: its generation, cursor, line count and next page key. An `append_logs`
whose `after` is the remembered cursor of the generation it reads SHALL create that next page without listing.
`log_end` SHALL give a remembered end only when that next page is absent. Every other case SHALL list.

#### Scenario: An append after the remembered cursor

- **WHEN** a store appends a page after the cursor its own last append stored
- **THEN** it makes 3 requests and no list: it reads the generation, creates the page and reads the generation

#### Scenario: An idle log

- **WHEN** `log_end` runs on a store that remembers the end, and no page was added since
- **THEN** it gives that end with 2 requests and no list

#### Scenario: An idle archiver round

- **WHEN** the `LogArchiver` reads a running container without new lines through a store that remembers its end
- **THEN** the store gets 2 requests and no list

#### Scenario: Another node appended

- **WHEN** store B appends after store A's last append, and A then appends after the cursor it remembers
- **THEN** A fails with `Conflict` and stores nothing
- **AND** A's `log_end` then gives B's cursor and line count

#### Scenario: A container removed elsewhere

- **WHEN** store B removes a container whose end store A remembers, and A appends with `Some(after)`
- **THEN** A fails with `Conflict` and writes no object

#### Scenario: A generation changed during a remembered append

- **WHEN** the generation changes between the page's create and the second read of a remembered append
- **THEN** the append runs again by listing, and fails with `Conflict` for an `after` the fresh container lacks

#### Scenario: More containers than the bound

- **WHEN** a store has appended to 1025 containers
- **THEN** its next append to the one used longest ago lists, as a store without memory does

### Requirement: Retention removes old containers from an object store

With `with_retention_days(days)`, `ObjectOutputStore::expire()` SHALL remove, as `remove` does, each container under
`<prefix>/containers/` with a name the store makes whose newest object, by the time the object store lists, is at
least `days` days old and still is when listed again just before; it SHALL give how many it removed. It SHALL find
old containers without reading any object's contents, and without a retention SHALL make no request.

#### Scenario: Old and fresh outputs on an object store

- **WHEN** a store with 30 days runs `expire` over one container last written 31 days ago and one 29 days ago
- **THEN** the first container's objects are gone, the second's are kept, and `expire` gives 1

#### Scenario: A long, live log

- **WHEN** a container's first pages are 40 days old and its newest page is 1 day old, with a retention of 30 days
- **THEN** `expire` keeps all of it

#### Scenario: Objects that are not the store's containers

- **WHEN** objects under `<prefix>/containers/notes/`, under `<prefix>/probes/` and beside the prefix are all older
  than the retention
- **THEN** `expire` leaves them

#### Scenario: A write during the expire

- **WHEN** an old container is written after `expire` listed it and before it lists the container again
- **THEN** `expire` keeps the container

#### Scenario: No retention on an object store

- **WHEN** a store without `with_retention_days` runs `expire`
- **THEN** it gives 0 and makes no request

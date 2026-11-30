## ADDED Requirements

### Requirement: `HttpActorApi` gives start-up code the actor API over HTTP

`cicada-client` SHALL offer `HttpActorApi`, built from an `ActorClient` and a `Worker`, implementing `ActorApi` with
the worker's id and hosted types. Create SHALL be `PUT /actors/{address}`, send `POST /actors/{address}/messages`
and watch `PUT /watches`, one request each; sends keep the client's same-id retry of three attempts.
`store_node()` SHALL be `None`. It SHALL add no route and no retry of its own.

#### Scenario: Create, send and watch over HTTP

- **WHEN** start-up code creates an actor twice, sends a message twice with one id and watches `*` twice through an
  `HttpActorApi`
- **THEN** create answers created then existed, the second receipt is a duplicate, and the watch is new then not

#### Scenario: Identity without a request

- **WHEN** start-up code asks an `HttpActorApi` for `node_id()` and `hosted_types()`
- **THEN** it gets the worker's id and hosted types without a request

### Requirement: `HttpActorApi` errors follow the HTTP status

An `HttpActorApi` call SHALL classify a failure as `fixtures/status.json`'s `actorApi` says, by the response's HTTP
status, never a problem body's: `400`, `409`, `413`, `422` and a request it cannot build are `Invalid`; a `404` of
`no-such-type` or `no-such-instance` is that kind, any other `404` `Fatal`; `408`, `429`, `502`, `503`, `504`,
transport failures and timeouts are `Unavailable`; any other status and an unreadable success body are `Fatal`.

#### Scenario: Refusals of the server

- **WHEN** start-up code creates an actor of an unregistered type, sends to an absent instance, and sends a payload
  the schema refuses
- **THEN** the calls fail with `NoSuchType`, `NoSuchInstance` and `Invalid`

#### Scenario: A server that does not answer

- **WHEN** the server answers `503`, or no server listens at the URL
- **THEN** the call fails with `Unavailable`

#### Scenario: A refused token

- **WHEN** the server answers `401` or `403`
- **THEN** the call fails with `Fatal`

#### Scenario: A problem body that claims another status

- **WHEN** the server answers `400` with a problem body whose status is `503`
- **THEN** the call fails with `Invalid`

#### Scenario: The classification as data

- **WHEN** the classifier is checked against `fixtures/status.json`'s `actorApi` for statuses 100 through 599
- **THEN** each status, and each `404` problem type, gets the kind the data names

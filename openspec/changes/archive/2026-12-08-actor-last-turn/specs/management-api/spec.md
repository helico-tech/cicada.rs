## ADDED Requirements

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

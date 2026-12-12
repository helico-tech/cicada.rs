## ADDED Requirements

### Requirement: The ready-made actors' timers leave no outcome when done

The placement pool's `Check`, each node's `Offer`, the scheduler's `Tick`, the container actor's `Poll` and the
node-down monitor's `Poll` SHALL be sent with `Retention::REMOVE_ON_DONE`, so that one ending `done` is not listed
among the outcomes and one ending `failed` is.

#### Scenario: A scheduler's tick

- **WHEN** a scheduler's `Tick` fires and its `Run` delivers the scheduled message
- **THEN** the outcomes of the scheduler list the `Run` and not the `Tick`

#### Scenario: A container's poll

- **WHEN** a container actor's `Poll` ends `done`
- **THEN** the outcomes of the container actor do not list it

#### Scenario: A failed timer stays

- **WHEN** a placement pool's `Check` ends `failed`
- **THEN** the outcomes of the pool list it

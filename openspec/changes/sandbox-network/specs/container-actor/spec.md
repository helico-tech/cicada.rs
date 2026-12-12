## ADDED Requirements

### Requirement: A container job owns its networks

The container actor SHALL ensure each network of its job's `networks` before it creates the container, and SHALL remove
each after `Remove` removed the container, leaving a network that another container still uses.

#### Scenario: The network before the container

- **WHEN** a job with one network creates its container on the fake runtime
- **THEN** the runtime saw `EnsureNetwork` of that network before `Create`

#### Scenario: The last container removes the network

- **WHEN** two containers share a network and the first is removed, then the second
- **THEN** the network remains after the first removal and is gone after the second

#### Scenario: A runtime without isolated networks

- **WHEN** `ensure_network` answers `Unsupported`, `InvalidSpec` or `Conflict`
- **THEN** the container ends `notStarted` with the runtime's message, and no container is created

#### Scenario: A removal that keeps failing

- **WHEN** `remove_network` fails on every try after the container was removed
- **THEN** after the removal rule's `max_errors` the actor logs a warning naming the network and ends `Removed`

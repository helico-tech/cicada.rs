## ADDED Requirements

### Requirement: The runtime removes one network

`ContainerRuntime::remove_network(name)` SHALL remove the network `name` when no container uses it and answer
`Removed`, answer `InUse` and keep it while a running container uses it, answer `Absent` when there is none, and
SHALL never remove a network of another name.

#### Scenario: A network in use

- **WHEN** a running container is attached to the network `n` and `remove_network("n")` is called
- **THEN** it answers `InUse` and `n` remains

#### Scenario: A free network

- **WHEN** no container uses `n`
- **THEN** `remove_network("n")` answers `Removed`, and a second call answers `Absent`

#### Scenario: A name that is a prefix of an id

- **WHEN** `remove_network` is called with the first characters of another network's id
- **THEN** it answers `Absent` and removes nothing

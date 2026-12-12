## ADDED Requirements

### Requirement: The runtime removes one network

`ContainerRuntime::remove_network(name)` SHALL remove the network `name` when no container uses it and answer
`Removed`, answer `InUse` and keep it while a container uses it, and answer `Absent` when there is none.

#### Scenario: A network in use

- **WHEN** a container is attached to the network `n` and `remove_network("n")` is called
- **THEN** it answers `InUse` and `n` remains

#### Scenario: A free network

- **WHEN** no container uses `n`
- **THEN** `remove_network("n")` answers `Removed`, and a second call answers `Absent`

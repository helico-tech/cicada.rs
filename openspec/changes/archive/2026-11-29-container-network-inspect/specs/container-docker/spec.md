## ADDED Requirements

### Requirement: Docker reads a network by its exact name and fails closed

The Docker runtime's `inspect_network` SHALL treat a network whose name is not exactly `name` as missing, though
Docker's inspect matches an id or its prefix too. It SHALL read `internal` and `isolated` as `ensure_network` does, and
SHALL report `isolated` as `false` when the agreed API version is below 1.48.

#### Scenario: A name that is an id prefix

- **WHEN** `inspect_network` is called with a prefix of an existing network's id that is not that network's name
- **THEN** it returns `None`

#### Scenario: An old daemon

- **WHEN** a network shows both isolated gateway modes in its options, and the agreed API version is 1.47
- **THEN** `inspect_network` reports `isolated` as `false`

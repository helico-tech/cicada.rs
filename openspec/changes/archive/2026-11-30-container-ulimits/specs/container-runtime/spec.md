## ADDED Requirements

### Requirement: A spec has ulimits

`ContainerSpec` SHALL have `ulimits`, a map from a limit's name to its soft and hard limit, empty by default.

#### Scenario: A spec without ulimits

- **WHEN** a spec is made with `ContainerSpec::new`
- **THEN** its `ulimits` are empty and the container gets the runtime's default limits

#### Scenario: No core dumps accepted

- **WHEN** a spec has the ulimit `core` soft 0 and hard 0
- **THEN** `create` accepts it

### Requirement: A spec's ulimits are checked before anything is made

`create` SHALL fail with `InvalidSpec`, making nothing, for a ulimit whose name is not one of Docker's names, whose
limit is below -1, or whose soft limit is above its hard limit, where -1 means unlimited. Docker and the fake runtime
SHALL refuse the same specs.

#### Scenario: An unknown ulimit

- **WHEN** a container is created with the ulimit `cores`
- **THEN** `create` fails with `InvalidSpec` naming it, and no container exists

#### Scenario: Soft above hard

- **WHEN** a container is created with `nofile` soft 4096 and hard 1024
- **THEN** `create` fails with `InvalidSpec`

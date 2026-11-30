## ADDED Requirements

### Requirement: Docker passes the ulimits

The Docker runtime SHALL pass `ulimits` as the container's resource limits, and SHALL send none when the spec has none.

#### Scenario: No core dumps

- **WHEN** a container is created with the ulimit `core` soft 0 and hard 0 and started
- **THEN** `ulimit -c` and `ulimit -Hc` in it print `0`

#### Scenario: A limit the host does not allow

- **WHEN** a container is created with `nofile` soft -1 and hard -1, above the kernel's `fs.nr_open`
- **THEN** `create` succeeds and `start` fails with the runtime's error

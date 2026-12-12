## ADDED Requirements

### Requirement: A container may name its OCI runtime

`ContainerSpec` SHALL carry an optional runtime name, checked for its form, that `DockerRuntime` passes to Docker; a
name the daemon does not know SHALL fail `create` as `InvalidSpec`.

#### Scenario: An unknown runtime

- **WHEN** a container with the runtime `cicada-no-such-runtime` is created on Docker
- **THEN** `create` fails with `InvalidSpec` and no container is left

#### Scenario: A malformed name

- **WHEN** a spec names the runtime `run sc` or `runsc.v1`
- **THEN** its check refuses it before any call to the daemon, on Docker and on the fake

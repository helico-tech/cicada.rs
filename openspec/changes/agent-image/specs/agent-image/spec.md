## ADDED Requirements

### Requirement: An agent image is built from the tag

`images/agent/Dockerfile` SHALL build, from the repository root, a `sandbox` target with a static `cicada-sandbox`
binary, a `command` target that runs the runner as process 1 as a user that is not root, and a `claude-code` target
with a pinned Claude Code.

#### Scenario: The binary is static

- **WHEN** the `sandbox` target is built
- **THEN** `/usr/local/bin/cicada-sandbox` is a statically linked Linux binary

#### Scenario: The command image

- **WHEN** a container of the `command` target starts
- **THEN** its process 1 is `cicada-sandbox run`, it runs as uid 10001, and `/work` and `/out` are its own

### Requirement: An agent run works on Docker

The E2E suite SHALL run `agent-run` with `DockerRuntime` on the `command` image, and its answers SHALL be those of
the fake runtime.

#### Scenario: A completed run

- **WHEN** a command run writes a valid result
- **THEN** it answers `completed` with the result, and no container of it is left

#### Scenario: An invalid result

- **WHEN** a command run writes a result its schema refuses
- **THEN** it answers `invalidOutput`

#### Scenario: A cancelled run

- **WHEN** a sleeping command run is cancelled
- **THEN** it ends cancelled, and no container of it is left

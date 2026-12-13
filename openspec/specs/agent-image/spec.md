# agent-image Specification

## Purpose
`images/agent/Dockerfile` builds the images an agent run's container uses: `sandbox`, the static runner alone, for a
user's own image; `command`, a small image with `git` whose process 1 is `cicada-sandbox run` as user `agent`; and
`claude-code`, the same with a pinned Claude Code. The E2E suite runs `agent-run` on them with real Docker.

## Requirements

### Requirement: An agent image is built from the tag

`images/agent/Dockerfile` SHALL build, from the repository root, a `sandbox` target with a static `cicada-sandbox`
binary, a `command` target that runs the runner as process 1 as a user that is not root, and a `claude-code` target
with a pinned Claude Code.

#### Scenario: The command image

- **WHEN** a command run on the `command` image reports `id -u`, `/proc/1/cmdline` and the owners of `/work` and
  `/out` in its result
- **THEN** it answers `completed`, with uid 10001, process 1 `cicada-sandbox run`, and both folders owned by uid 10001

#### Scenario: The Claude Code image

- **WHEN** a command run on the `claude-code` image runs `claude --version`
- **THEN** it answers `completed`

### Requirement: An agent run works on Docker

The E2E suite SHALL run `agent-run` with `DockerRuntime` on the built images, and SHALL leave no agent container
behind.

#### Scenario: A completed run

- **WHEN** a command run writes a valid result
- **THEN** it answers `completed` with the result, and no container of it is left

#### Scenario: An invalid result

- **WHEN** a command run writes a result its schema refuses
- **THEN** it answers `invalidOutput`

#### Scenario: A cancelled run

- **WHEN** a sleeping command run is cancelled
- **THEN** it ends cancelled, and no container of it is left

### Requirement: An image target for the door

`images/agent/Dockerfile` SHALL have a target `door` that runs `cicada-sandbox door` as user 10001 with CA certificates
and the tools secret files need.

#### Scenario: The door image

- **WHEN** the target `door` is built and run with a `door.json` and a key in `/in`
- **THEN** the door answers `GET /ready` on its listen address, as user 10001

### Requirement: The images' git reads a reftable mirror

The `command` and `claude-code` targets of `images/agent/Dockerfile` SHALL be built on Debian trixie, so that the
runner and the changes step clone a run's mirror made with `--ref-format=reftable`.

#### Scenario: A reftable mirror

- **WHEN** a command run with changes on the `command` image, and one on the `claude-code` image, checks a commit out of
  a bare mirror made with `--ref-format=reftable`, with two branches whose names differ only in case, and writes
  `git rev-parse HEAD` as its result
- **THEN** each answers `completed`, with that commit as its result and as its changes' base

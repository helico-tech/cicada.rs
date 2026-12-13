# Proposal

## Why

`DockerRuntime::start_with_files` hangs now and then until a long-running container exits, found while diagnosing an
`AgentRunDockerTest` flake (2026-12-13): after it writes the secret files and half-closes stdin, it reads the attach
until it ends, and Docker ends it only when stdin is copied *and*, for a `StdinOnce` container that is already
running when the daemon reaches that point, when the container stops (`daemon/attach.go`, `docker-v29.4.0`). On
OrbStack 13 to 30% of such starts hang. The container actor runs one turn at a time, so its `Stop`, `Remove` and
deadline wait behind the start: a door keeps running after its run ends, its run's `doorEnd` runs out its 2 minutes
and loses the door's usage, and the actor is freed only by `CONTAINER_MAX_TURN` (35 minutes). Every release since
0.28.1, which brought secret files, has it.

## What Changes

- `start_with_files` returns once it has written the files and closed its side of stdin, without reading the attach
  to its end. The wrapper still exits 1 when the files did not arrive, which the actor reports as today.
- An E2E step in `ContainerDockerTest`: twenty long-running containers started with secret files, each start bounded.

## Lane

Release: now

## Order

After `sandbox-app-tools-run`. Before `sandbox-actor-tool`.

## Impact

Crates: cicada-containers, cicada-e2e.

No public API, wire format or contract changes.

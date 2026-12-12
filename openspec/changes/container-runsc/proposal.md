# Proposal

## Why

A Docker container shares the machine's kernel. With authors who are not trusted and an agent with a shell, ADR 0097
lets a host run containers under gVisor (`runsc`) instead.

## What Changes

- `ContainerSpec` gains an optional OCI runtime name, such as `runsc`; none keeps the daemon's default.
- `DockerRuntime` passes it to Docker; a runtime the daemon lacks fails `create` with its own error.
- The catalog of `cicada-agents` can name it per image.

## To decide

- Whether names are checked against a list, as `sysctls` are.

## Out of scope

- Installing gVisor on a machine.

## Order

After `agent-inputs`. Before `flow-runs-projection`.

## Impact

Crates: cicada-containers, cicada-agents.

An additive field in a public struct marked `non_exhaustive`. A Docker test needs gVisor and is skipped without it.

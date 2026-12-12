# Proposal

## Why

A Docker container shares the machine's kernel. With authors who are not trusted and an agent with a shell, ADR 0097
lets a host run containers under gVisor (`runsc`) instead.

## What Changes

- `ContainerSpec` gains an optional OCI runtime name, such as `runsc`; none keeps the daemon's default.
- `DockerRuntime` passes it to Docker; a runtime the daemon lacks fails `create` with its own error.
- The catalog of `cicada-agents` can name it per image.

## Decided

In the change loop on 2026-12-12, under the owner's standing yes: names are checked for their form, not against a list
(`design.md`).

## Out of scope

- Installing gVisor on a machine.

## Order

After `agent-inputs`. Before `flow-runs-projection`.

## Impact

Crates: cicada-containers, cicada-agents.

An additive field in a public struct marked `non_exhaustive`. A Docker test of an unknown runtime; no test runs under gVisor (`design.md`).

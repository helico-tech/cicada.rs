# Proposal

## Why

The agent sandbox (ADR 0097) takes one fixed spec per run, checked for its author against the host's policy. This
change starts the crate `cicada-agents` with that spec and its check, before any run exists, so the run of `agent-run`
builds on a checked, resolved spec. Split from `agent-run` on 2026-12-12 (the run, the image and the spec were too much
for one change).

## What Changes

- A new crate `cicada-agents`; the dependency on `cicada-containers` comes with `agent-run`.
- `RunSpec`: plain JSON with the harness, the image (a catalog name), the prompt, the instructions and skills, the
  inputs by value, the mounts (catalog names) and the Git checkout, the limits and the output schema; no secret, no
  image reference, host, path or URL typed by an author.
- `RunPolicy`: checks a spec for an `Author` and resolves its catalog names; a refusal names its rule.
- `Catalog`: the ready-made policy from plain config: images, mounts and limits per group of authors.

## Decided

- The catalog is a serde struct a host builds in Rust or reads from TOML; the shapes and caps are in `design.md`.

## Out of scope

- The run: `agent-run`. The image: `agent-image`.
- Models, egress profiles, tools and the trifecta rule: the door's changes, which bring the parts they mark.

## Order

After `sandbox-mcp`. Before `agent-run`.

## Impact

Crates: cicada-agents.

A new crate and its workspace entry. No flow contract yet. The docs handoff starts the crate's guide.

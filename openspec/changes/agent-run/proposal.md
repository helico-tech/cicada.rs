# Proposal

## Why

The agent sandbox (ADR 0097) is a ready-made run: one spec in, one answer out. This change builds the run itself in
`cicada-agents`, on Cicada's container actor, with the agent container on no network. Command runs work from this
change on; agent runs that need the LLM wait for `sandbox-door-llm`. The spec and the policy come from `agent-spec`;
the image from `agent-image`.

## What Changes

- The run, a flow under the host's type name: check the spec with the policy again (the journal keeps the answer);
  take a permit and a place when the host gives pools; start the agent container as a container actor child, with
  `/in/run.json` in `cicada-sandbox`'s `RunFile` format, the instructions, skills and inputs under `/in`, the mounts,
  the limits and no network; wait for its end; remove it; answer once with `RunEnd` (`completed`, `refused`,
  `notStarted`, `timedOut`, `invalidOutput`, `failed`, `stopped`), the session id, the output store's key and the
  usage, read from `/out/end.json`. The run checks `/out/result.json` against the schema again on the node, as the
  agent can write it. Cancelling removes the container. No retries.
- Tests on virtual time with `TestActors` and `FakeRuntime`.

## To decide

- The flow's steps and their journal, so later changes add the network and the door without a new contract, or with
  `type-versions`.
- The labels and child keys the run gives its children (`actor-labels`, `actor-child-key`).
- How `cicada-agents` gets `RunFile` and `RunnerEnd`: a dependency on `cicada-sandbox`'s library.

## Findings to take

From the design review of `agent-spec` (2026-12-12): `cicada-agents` gains its dependency on `cicada-containers` here,
maps its own `MountKind` and `Pull` onto the container crate's, and gets its exemption in
`scripts/ci/dependency-trees.sh` (ADR 0097 already decided the dependency; ADR 0056 forbids it for other crates). What
the run does with `PolicyError::Unavailable` (retry the step, or answer) is decided here.

## Out of scope

- The network and the door: `sandbox-door-llm`.
- The follower and live transcripts: `agent-transcripts`.
- Inputs by reference: `agent-inputs`.
- The image and the run in Docker: `agent-image`.

## Order

After `agent-spec`. Before `agent-image`.

## Impact

Crates: cicada-agents.

A new flow contract under the host's type name. The docs handoff adds the run to the crate's guide.

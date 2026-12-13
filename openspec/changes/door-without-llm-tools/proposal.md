# Proposal

## Why

`sandbox-door-command`'s code review (2026-12-13) noted:

- The run copies a policy's `tools` and `app` into the door's request whatever the harness
  (`crates/cicada-agents/src/run.rs`), so a host's own policy that answers MCP servers for a `command` spec with an
  egress profile gives that run's door those tools, and the `secret` step reads their secrets. The catalog never does
  this (`tool.harness`), and the design keeps tools with `claudeCode`, but nothing enforces it for a host's policy.
- The `door` subcommand's help and its `--in` doc (`crates/cicada-sandbox/src/main.rs`) still say the door serves the
  LLM with the key from `keyFile`.
- Only the E2E test shows that a door without the LLM part answers `GET /ready`.

## What Changes

- A `command` run's door gets no MCP servers or app tools: the run drops those its policy gives.
- The `door` subcommand's help names the door without the LLM part.
- A unit test for `GET /ready` on such a door.

## Decided

- Drop the tools of a `command` run, as its LLM section is dropped without a profile: design, decision 1.

## Order

After `run-usage-whole-run`.

## Impact

Crates: cicada-agents, cicada-sandbox.

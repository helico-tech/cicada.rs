# Proposal

## Why

An agent run needs the LLM, and the LLM needs a key the agent must never see (Factory's issues 0098 and 0099). ADR 0097
puts the key in a door container, the agent's only route out. `sandbox-door-llm` was too large for one change, so it is
split in two (2026-12-12, in the change loop): this change builds the door program in `cicada-sandbox`, tested against
a fake upstream; `sandbox-door-llm` runs it in a run, with the network, the image, the secret store and the runner's
side.

## What Changes

- `cicada-sandbox door`: it reads its config and the real key from files, answers `GET /ready`, and serves the
  Anthropic messages and token-counting endpoints behind the run token: it swaps in the key and keeps the response
  streaming. What it costs (the usage, the budget, `/out/usage.json`) is `sandbox-door-budget`, split off after
  design review 8.
- It refuses another endpoint, a model the config does not list, a top-level field, message key, block type or block
  key it does not know, a server-side tool the config does not name, any MCP server in a request (Claude Code reaches
  the door's own MCP server of `sandbox-door-mcp` directly), and content the API would fetch from outside or from the
  organisation's files.

## Order

After `projection-changes`. Before `sandbox-door-budget`.

## Impact

Crates: cicada-sandbox.

A new command of the binary and its config format, behind a new default feature. No Cicada crate changes. The docs
handoff carries the door's rules for the agents guide.

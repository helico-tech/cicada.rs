# Proposal

## Why

An agent run needs the LLM, and the LLM needs a key. In Factory today the key sits in the agent's environment, where
its shell can read it (Factory's issue 0099), and the agent reaches any host (its issue 0098). ADR 0097 gives each run
its own network and a door container that holds the secrets and is the agent's only route out.

## What Changes

- The run makes a network of its own, `internal` and `isolated`, and starts the door before the agent; its cleanup
  removes both and the network.
- `cicada-sandbox door`: it gets its config and the real key as secret files, and serves the LLM behind a random run
  token: it swaps in the key, keeps the response streaming, counts the usage, and refuses the next request once the
  run's cost budget is spent, so the run ends `budgetExceeded`.
- The door passes only the messages and token-counting endpoints and the catalog's models, and refuses a request with
  a server-side tool (web search, web fetch, code execution) or an MCP server in it unless the catalog names it.
- The runner points Claude Code at the door, with the run token as its key.
- `SecretStore`, the node-side trait the run resolves the key from.

## To decide

- How the run knows the door is ready.
- How usage is counted from a streamed response, and what a budget spent in the middle of a response does.
- API keys only at first (no Claude subscription token), as ADR 0097 says.

## Out of scope

- Other hosts: `sandbox-door-egress`. MCP: `sandbox-door-mcp`.
- Upstreams other than Anthropic's.

## Order

After `projection-api`. Before `sandbox-door-egress`.

## Impact

Crates: cicada-sandbox, cicada-agents.

Needs Docker 28 or later for isolated networks. Docker tests for the door: a refused endpoint, a token of another run,
a spent budget. The docs handoff carries the setup for the guide.

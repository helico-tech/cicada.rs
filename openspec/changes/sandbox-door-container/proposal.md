# Proposal

## Why

The door program (`sandbox-door`, `sandbox-door-budget`) must run beside the agent, on the run's network and on one
with a route out, holding the real key the agent never sees (ADR 0097, part 7). Split from `sandbox-door-llm` on
2026-12-12, in the change loop.

## What Changes

- An image target `door`, with the CA certificates the door needs to check the upstream and the shell tools
  `secret_files` needs.
- The catalog's LLM section: the upstream, the name of the key's secret, the models with their prices and
  `contextTokens`, the betas, and the budget (default and maximum); no server tools yet (`sandbox-door-egress` adds them
  with their exit marks, as `web_fetch` and `web_search` are a way out).
- `SecretStore`, the node-side trait the run resolves the key from (ADR 0097: `get(name)`).
- The run starts the door before the agent, on the run's network (alias `door`) and the catalog's egress network,
  with `door.json` and the key as secret files and a random run token; the door listens only on its address on the
  run's network. The run stops the door after the agent, waiting longer than the door's 5 seconds and its last write.
- A run spec that asks for Claude Code gets the door; a `command` run gets none.

## To decide

- How the door finds its address on the run's network (its alias resolved at start, or an address the run gives).
- What a catalog without an LLM section does with a Claude Code run: refuse it, or run it without the door.

## Findings to take

From the design reviews of `sandbox-door` (2026-12-12): the catalog's prices are the highest tier of each model (long
context included); its `betas` are the ten names in `sandbox-door/recording.md`, refreshed with each bump of the image;
its models include the one a subagent may pick (`haiku`); every request carries `max_tokens` 128000, which the budget's
worst case uses. The door's default `--listen 0.0.0.0:8080` serves every network of its container; the run token is
meant to work only on the run's network. With server tools the door's cost is no upper bound. From the build of
`sandbox-door`: the door checks the upstream's certificate against the system's roots, so its image needs CA
certificates (the `sandbox` target is `FROM scratch`).

## Order

After `sandbox-network`. Before `sandbox-door-llm`.

## Impact

Crates: cicada-agents, cicada-sandbox, cicada-e2e.

A new image target; new catalog fields; a new public trait. The docs handoff carries the catalog's LLM section and
the secret store for the agents guide.

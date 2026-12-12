# Proposal

## Why

An agent run needs the LLM, and the LLM needs a key. In Factory today the key sits in the agent's environment, where
its shell can read it (Factory's issue 0099), and the agent reaches any host (its issue 0098). ADR 0097 gives each run
its own network and a door container that holds the secrets and is the agent's only route out.

## What Changes

- The run makes a network of its own, `internal` and `isolated`, and starts the door before the agent; its cleanup
  removes both and the network.
- The door program comes from `sandbox-door` (split on 2026-12-12). The run starts it in a container of its own on the
  run's network and one with a route out, with its config and the real key as files, and a random run token; a spent
  budget, read from the door's `/out/usage.json`, ends the run `budgetExceeded`, and the usage goes into `RunEnd`.
- An image target for the door, built as the others are, with the CA certificates the door needs.
- The runner waits for the door's `GET /ready`, then points Claude Code at the door, with the run token as its key.
- The catalog's models, prices and budget, which the door's config is made from.
- `SecretStore`, the node-side trait the run resolves the key from.

## To decide

- API keys only at first (no Claude subscription token), as ADR 0097 says.

## Out of scope

- Other hosts: `sandbox-door-egress`. MCP: `sandbox-door-mcp`.
- Upstreams other than Anthropic's.

## Findings to take

From the design review of `sandbox-door` (2026-12-12): a catalog that allows the server tools `web_fetch` or
`web_search` makes the LLM upstream a way out, an `exit` of ADR 0097's rule of three; the catalog marks it so. The
catalog's prices are the highest tier of each model (long context included), as the door's cost is an upper bound.

From the recording of the pinned Claude Code (`sandbox-door/recording.md`, 2026-12-12): the catalog's `betas` are the
ten names listed there, refreshed with each bump of the image; its `models` include the one a subagent may pick
(`haiku`), as Claude Code's Agent tool offers it; every request carries `max_tokens` 128000.

From `sandbox-door`'s round 3: the door takes plain `http` only to a loopback address, so the Docker test of a run
with the door needs another way to a fake upstream on the run's network (a test CA the door trusts, or a fake that
listens with TLS); decide it here.

From `sandbox-door`'s round 6: the door's default `--listen 0.0.0.0:8080` serves every network of its container; the
run token is meant to work only on the run's network (ADR 0097), so this change starts the door on its address there.

From `sandbox-door`'s round 9 (Q1) and `sandbox-door-budget`'s round 1: the block keys and betas were checked against a
fake upstream's answers only; before the catalog is final, one recorded run against the real API with the owner's key
(the owner's yes needed: it spends money) checks the keys the API puts in its answers. When the run stops the door, it
waits more than the door's 5 seconds and the write of `usage.json` before it kills it. With `serverTools`, the door's
cost is no upper bound (`sandbox-door-budget` decision 3): the catalog says so beside its exit mark.

From the build of `sandbox-door` (2026-12-12): the door checks the upstream's certificate against the system's root
certificates, so the image it runs in needs CA certificates (the `sandbox` target is `FROM scratch`); its block-key
lists come from the builder's reading of the API reference, to check against the real API's answers.

## Order

After `sandbox-door-budget`. Before `sandbox-door-egress`.

## Impact

Crates: cicada-sandbox, cicada-agents, cicada-e2e.

Needs Docker 28 or later for isolated networks. Docker tests for the door: a refused endpoint, a token of another run,
a spent budget. The docs handoff carries the setup for the guide.

# Design

The second piece of the door line (ADR 0097, part 7): a Claude Code run starts the door in a container of its own,
before the agent, on the run's network (`sandbox-network`) and the operator's egress network, with its config and the
real key as secret files. The agent does not use the door yet; `sandbox-door-llm` points Claude Code at it. Version:
the next minor (it lands after `sandbox-network`, which is BREAKING).

## Decisions

1. **The image.** A target `door` in `images/agent/Dockerfile`: `alpine` (pinned) with `ca-certificates`, for the
   upstream's certificate, and the `/bin/sh`, `dd` and `chmod` that `secret_files` needs; the static `cicada-sandbox`
   of the `build` stage; user 10001; a `/out` it owns; the entrypoint `cicada-sandbox door --in /in --out /out
   --listen door:8080`. The E2E suite builds it beside the others.

2. **The door listens on its run-network name.** `--listen` takes a host name as well as an address (tokio's `bind`
   resolves it already): the door resolves it once at start and binds every address it gives, so a network with IPv6
   works (round 1, note 4); a name that does not resolve, or an address the container does not have (the bind fails),
   exits 2 before `/ready`. On the run's network Docker resolves the alias `door` to the door's address there, so the
   run token works on that network only, not on the egress network.

3. **The catalog's LLM section, and how it reaches the run** (round 1, B1). `CatalogConfig.llm`, optional: `image` (a
   key of `images`), `upstream`, `keySecret` (the secret's name), `egressNetwork` (an existing Docker network with a
   route out, the operator's: the door joins it and never makes or removes it), `models` (each model's prices per
   million input, output, 5-minute and 1-hour cache-write and cache-read tokens, per server-tool request, and its
   `contextTokens`), `defaultModel` (a key of `models`), `betas`, and `budget` (`default` and `max`, USD). No server
   tools: `sandbox-door-egress` adds them with their exit marks. Amounts are exact decimals of at most 6 places, kept
   as whole micro-dollars (`u64`), so `CatalogConfig` and `Resolved` keep `Eq`. `Catalog::new` checks it by making
   the `DoorFile` it would give and running the door's own check and URL rule on it, so a catalog that passes gives
   doors that start (round 1, note 1). The policy's answer carries it: `Resolved.llm: Option<ResolvedLlm>` (the door's
   image, upstream, key secret, egress network, models, betas, budget, and the door's CPU and memory limits, the
   catalog's defaults), journaled by the `check` step as `Resolved` is. A host's own `RunPolicy` that leaves it out
   gets the refusal below for a `claudeCode` spec.

4. **Which runs get a door.** A run of the `claudeCode` harness gets one; a `command` run gets none. A `claudeCode`
   spec whose `Resolved` has no `llm` is refused with the rule `llm.missing`; a spec's `model` that is not a key of
   `models` with `llm.model` (dotted, as `image.unknown`; round 1, note 3); a spec without `model` runs the catalog's
   `defaultModel`, written to the run file. The door's budget is the catalog's `default` (`sandbox-door-usage` adds a
   spec's own).

5. **`SecretStore`.** `pub trait SecretStore: Send + Sync { fn get(&self, name: &str) -> Result<Option<Secret>,
   SecretError>; }`, synchronous, as the flow and the door's job read it outside an await; `Secret` holds bytes and
   prints as `Secret(..)`. `FolderSecrets::new(path)` reads the file `<path>/<name>` (a name of `[A-Za-z0-9._-]`, not
   `.` or `..`), which fits Docker's and Kubernetes' secret folders. `AgentRuns::with_secrets(store)`; without one, a
   `claudeCode` run ends `notStarted` with the reason `door`.

6. **The door's container.** A container job `DoorContainer`, hosted through `AgentRuns::door()` beside
   `container()`, with the type name `R::TYPE` plus `.door`, and the actor key of the run's id with `-door`, so its
   container's name is the settings' prefix, the id and `-door`, never the agent's (round 1, B3). Its request holds
   the run's network, the egress network, the image, the `DoorFile` without the key (the run token, the upstream,
   `keyFile: "key"`, the prices, the betas, the budget), the secret's name and the run's time limit; never the key: its
   `inputs` read the secret at create time and write `/in/door.json` and `/in/key` as secret files on a tmpfs at
   `/in`, so the key is in no state, journal or log. Its `networks` is the run's network (`sandbox-network`: the last
   container of the run removes it); it joins the run's network with the alias `door`, and the egress network. Its
   `timeout` is the run's time limit plus 30 minutes, never the settings' default (round 1, note 2). It is hardened as
   the agent is (capabilities dropped, `no_new_privileges`, a pids limit), with `ResolvedLlm`'s limits. Its containers
   carry the door type's label: a host that runs an `OrphanWatch` of the agent type adds one of the door type; the
   door has no log archiver, so its stderr is read with `docker logs` while it lives. A missing egress network is
   Docker's 404 at create, which the job's create maps to `InvalidSpec`, so the door ends `notStarted` at once rather
   than retrying (round 1, note 2). The run token is random per run, made at the `door` step and kept in the run's
   journal and the door's request: the agent will hold it anyway (`sandbox-door-llm`).

7. **The run's steps** (round 1, B2). A step `door` after the pools and before `start`: it reads the secret once from
   the store, without keeping it, so a missing secret or store ends the run `notStarted` (reason `door`, naming the
   secret) before any container is made; then it creates and starts the door child, pinned to the place's node like
   the agent, and goes on: the container actor answers only at the end, so the run does not wait for the door to be
   up (`sandbox-door-llm`'s runner waits for its `/ready`). The run then waits for the agent's end as now. After it,
   and on the `noEnd` and cancel paths, the run sends the door `Stop` and waits for the door's end (at most its
   `stop_grace` and 2 minutes), then removes the agent and the door. A door that ended by itself (any end the run's
   `Stop` did not cause) makes a run that did not complete end `failed` with the reason `door` and the door's end
   message; a completed run stays `completed`. `AgentRuns` raises its settings' `stop_grace` to at least 10 s for the
   door's type, above the door's 5 seconds and its last write (round 1, note 2). `AGENTS_VERSION` rises, as the
   flow's steps and the containers' requests change; the contract snapshots are regenerated.

## Tests

Fake runtime: a `claudeCode` run reads its secret, then creates and starts the door (key `<id>-door`) before the
agent, with the run's network (alias `door`) and the egress network, `/in/door.json` and `/in/key` as secret files,
and no key in any request, state or journal; a missing secret or store ends the run `notStarted` (`door`) with no
container; a `command` run has no door; a catalog without `llm` refuses a `claudeCode` spec (`llm.missing`), an
unlisted model is refused (`llm.model`) and a spec without one runs `defaultModel`; a catalog whose `llm` the door's
check refuses fails to load; after the agent the door is stopped, its end awaited, and both removed, also on `noEnd`
and cancel; a door that ends by itself before the agent ends a run that did not complete `failed` (`door`); a missing
egress network ends the door `notStarted` at once. `cicada-sandbox`: `--listen door:8080` binds every address the name
gives; a name that does not resolve, or an address not its own, exits 2. `FolderSecrets`: a file read, a missing one
`None`, a bad name an error. E2E (`AgentRunDockerTest`, round 1, B4): the suite builds a test image `e2e/images/fake-
claude` from the `claude-code` target, whose `claude` is a script that asks `door:8080/ready` over bash's `/dev/tcp`
and writes the answer to `/out`; a `claudeCode` run with that image in the test catalog ends with the door's `204` in
its outputs, a door container on the run's network and the egress network while it ran, and no container or network
of the run after.

## Breakage

- A `claudeCode` run under a catalog without `llm` is refused; it could not reach the LLM before either (no
  network). New public items: `SecretStore`, `Secret`, `SecretError`, `FolderSecrets`, `AgentRuns::with_secrets`,
  `AgentRuns::door`, `DoorContainer`, the catalog's `llm`, `Resolved.llm` and `ResolvedLlm` (a new field of a public
  struct: a host that builds `Resolved` with a literal adds it). A host hosts the door type beside the container type,
  and an `OrphanWatch` of it if it watches the agent's.
- Handoff: the catalog's LLM section, the secret store and the door's type for the agents guide; the image target in
  the operations guide; the `cicada-agents` and `cicada-sandbox` rows of `docs/architecture.md`.

## Design review

Round 1 (`sandbox-door-container.design.1`, not yet): B1 the LLM section reaches the run in `Resolved.llm`, amounts as
whole micro-dollars to keep `Eq`; B2 the flow reads the secret before any container, does not wait for the door to be
up, waits for the door's end after the agent's, and a door that ends by itself fails a run that did not complete; B3
the door's key `<id>-door`, its label and no archiver; B4 the E2E with a fake `claude` that asks the door. Notes taken:
the catalog checked by the door's own check, a missing egress network at once, the door's timeout and `stop_grace`,
dotted rule names and `defaultModel`, every address of the name, the requirement on one container modified.

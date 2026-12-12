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

2. **The door listens on its run-network name.** `--listen` takes a host name as well as an address: a name is
   resolved once at start and must give one address, which the door binds; a name that does not resolve, gives several
   addresses, or an address the container does not have (the bind fails) exits 2 before `/ready`. On the run's
   network Docker resolves the alias `door` to the door's address there, so the run token works on that network
   only, not on the egress network (the finding of `sandbox-door`'s round 6).

3. **The catalog's LLM section.** `CatalogConfig.llm`, optional: `image` (a key of `images`), `upstream`,
   `keySecret` (the secret's name), `egressNetwork` (an existing Docker network with a route out, the operator's: the
   door joins it and never makes or removes it), `models` (each model's prices per million input, output, 5-minute
   and 1-hour cache-write and cache-read tokens, per server-tool request, and its `contextTokens`), `betas`, and
   `budget` (`default` and `max`, USD). No server tools: `sandbox-door-egress` adds them with their exit marks.
   `Catalog::new` checks it as the door checks `door.json` (a model at least, no empty beta, `contextTokens` above 0,
   `default` at most `max`, the image known). The catalog's documented example uses the highest price tier of each
   model, the ten betas of `sandbox-door/recording.md` and the models Claude Code picks, the subagent's `haiku`
   included.

4. **Which runs get a door.** A run of the `claudeCode` harness gets one; a `command` run gets none. A `claudeCode`
   spec under a catalog without `llm` is refused with the rule `llm` ("the catalog gives no LLM"): on its internal
   network the agent could reach nothing. A spec's `model` that is not a key of `models` is refused with the rule
   `model`. The door's budget is the catalog's `default` (`sandbox-door-usage` adds a spec's own).

5. **`SecretStore`.** `pub trait SecretStore: Send + Sync { fn get(&self, name: &str) -> Result<Option<Secret>,
   SecretError>; }`, synchronous, as the job reads it in `inputs`; `Secret` holds bytes and prints as `Secret(..)`.
   `FolderSecrets::new(path)` reads the file `<path>/<name>` (a name of `[A-Za-z0-9._-]`, not `.` or `..`), which
   fits Docker's and Kubernetes' secret folders. `AgentRuns::with_secrets(store)`; without one, a door run ends
   `notStarted`.

6. **The door's container.** A container job `DoorContainer`, hosted through `AgentRuns::door()` beside
   `container()`, with the type name `R::TYPE` plus `.door`. Its request holds the run's network, the egress network,
   the image, the `DoorFile` without the key (the run token, the upstream, `keyFile: "key"`, the models' prices, the
   betas, the budget) and the secret's name; never the key: its `inputs` read the secret from the store at create
   time and write `/in/door.json` and `/in/key` as secret files on a tmpfs at `/in`, so the key is in no state, journal
   or log. A missing secret ends the door `notStarted` with the secret's name. Its `networks` is the run's network
   (`sandbox-network`: the last container of the run removes it); it joins the run's network with the alias `door`
   and the egress network. It is hardened as the agent is (capabilities dropped, `no_new_privileges`, a pids limit),
   with the catalog's default CPU and memory limits. The run token is random per run, made at the `door` step and kept
   in the run's journal and the door's request: the agent will hold it anyway (`sandbox-door-llm`).

7. **The run's steps.** A step `door` after the pools and before `start`: it creates and starts the door child,
   pinned to the place's node like the agent. A door that ends `notStarted` or `failed` before the agent starts ends
   the run `notStarted` with the reason `door` and the door's message, without an agent. After the agent's end the run
   stops the door (the settings' `stop_grace`, 10 s by default, longer than the door's 5 seconds and its last write),
   removes the agent, then the door; cancel does the same. `AGENTS_VERSION` rises, as the flow's steps and the
   containers' requests change; the contract snapshots are regenerated.

## Tests

Fake runtime: a `claudeCode` run creates and starts the door before the agent, with the run's network (alias
`door`) and the egress network, `/in/door.json` and `/in/key` as secret files, and no key in any request or journal; a
missing secret ends the run `notStarted` (`door`); a `command` run has no door; a catalog without `llm` refuses a
`claudeCode` spec, and an unlisted model is refused; the door is stopped and removed after the agent, also on cancel.
`cicada-sandbox`: `--listen door:8080` with a name that resolves to one local address binds it; a name that does not
resolve, or resolves to an address not its own, exits 2. `FolderSecrets`: a file read, a missing one `None`, a bad name
an error. E2E (`AgentRunDockerTest`): a `claudeCode` run that runs `claude --version` gets a door on its network,
the door answers `/ready` on `door:8080` from the agent's network, and both containers and the network are gone after.

## Breakage

- A `claudeCode` run under a catalog without `llm` is refused; it could not reach the LLM before either (no
  network). New public items: `SecretStore`, `Secret`, `SecretError`, `FolderSecrets`, `AgentRuns::with_secrets`,
  `AgentRuns::door`, `DoorContainer`, the catalog's `llm`. A host hosts the door type beside the container type.
- Handoff: the catalog's LLM section, the secret store and the door's type for the agents guide; the image target in
  the operations guide; the `cicada-agents` and `cicada-sandbox` rows of `docs/architecture.md`.

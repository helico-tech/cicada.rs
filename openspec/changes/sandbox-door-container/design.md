# Design

The third piece of the door line (ADR 0097, part 7): a Claude Code run starts the door in a container of its own,
before the agent, on the run's network (`sandbox-network`) and the operator's egress network, with the config of
`Resolved.llm` (`sandbox-door-catalog`) and the real key as secret files. The agent does not use the door yet;
`sandbox-door-llm` points Claude Code at it. Version: the next minor, after `sandbox-network`. One builder may take it
with `sandbox-door-catalog` (ADR 0083).

## Decisions

1. **The image.** A target `door` in `images/agent/Dockerfile`: `alpine` (pinned) with `ca-certificates`, for the
   upstream's certificate, and the `/bin/sh`, `dd` and `chmod` that `secret_files` needs; the static `cicada-sandbox`
   of the `build` stage; user 10001; a `/out` it owns; the entrypoint `cicada-sandbox door --in /in --out /out
   --listen door:8080`. The E2E suite builds it beside the others.

2. **The door listens on its run-network name.** `--listen` takes a host name as well as an address: the door resolves
   it once at start and binds every address it gives, so a network with IPv6 works; a name that does not resolve, or
   an address the container does not have (the bind fails), exits 2 before `/ready`. On the run's network Docker
   resolves the alias `door` to the door's address there, so the run token works on that network only.

3. **The door's container.** A container job `DoorContainer`, hosted through `AgentRuns::door()` beside
   `container()`, with the type name `R::TYPE` plus `.door` and the actor key of the run's id. Its containers have a
   prefix of their own, the settings' prefix with `door-`, so the container actor's prefix label tells doors and
   agents apart: an `OrphanWatch` of either type reports only its own, and `AgentRuns`' log archiver, which works by
   the agent's prefix, never takes a door's logs (round 2, B1). Its request holds the run's network, the egress
   network, the image, the `DoorFile` without the key (the run token, the upstream, `keyFile: "key"`, the prices, the
   betas, the budget), the secret's name and the run's time limit; never the key: its `inputs` read the secret at
   create time and write `/in/door.json` and `/in/key` as secret files on a tmpfs at `/in`, so the key is in no state,
   journal or log. Its `networks` is the run's network (`sandbox-network`: the last container of the run removes it);
   it joins the run's network with the alias `door`, and the egress network. Its `timeout` is the run's time limit
   plus `END_ROOM`, as long as the agent may live (round 2, note 1). It is hardened as the agent is (capabilities
   dropped, `no_new_privileges`, a pids limit), with `ResolvedLlm`'s door limits. A missing egress network fails the
   door's create like any runtime error the runtime does not class: it is retried until the door ends `failed`
   (`runtimeErrors`), and the run sees it after the agent's end (decision 4; round 2, B2). The run token is random per
   run, made at the `door` step and kept in the run's journal and the door's request: the agent will hold it anyway.

4. **The run's steps.** A step `door` after the pools and before `start`, run only when the journaled `Resolved` has
   `llm`, so a run in flight at the upgrade, checked without it, replays its `start` as before (round 2, note 4): it
   reads the secret once from the store, without keeping it, so a missing secret or store ends the run `notStarted`
   (reason `door`, naming the secret) before any container is made; then it creates and starts the door child, pinned
   to the place's node like the agent, and goes on: the container actor answers only at the end, so the run does not
   wait for the door to be up (`sandbox-door-llm`'s runner waits for its `/ready`). The run then waits for the agent's
   end as now. After it, and on the `noEnd` and cancel paths, the run sends the door `Stop` and waits for the door's
   end (at most its `stop_grace` and 2 minutes), then removes the agent and the door. A door that ended by itself (any
   end the run's `Stop` did not cause) makes a run that did not complete end `failed` with the reason `door` and the
   door's end message; a completed run stays `completed`. The door's type gets `AgentRuns`' settings with a
   `stop_grace` of at least 10 s, above the door's 5 seconds and its last write. `AGENTS_VERSION` rises, as the flow's
   steps change; the contract snapshots are regenerated.

## Tests

Fake runtime: a `claudeCode` run reads its secret, then creates and starts the door (its own prefix, `door-`) before
the agent, with the run's network (alias `door`) and the egress network, `/in/door.json` and `/in/key` as secret
files, and no key in any request, state or journal; a missing secret or store ends the run `notStarted` (`door`) with
no container; a `command` run, and a run whose journaled `Resolved` has no `llm`, has no door; after the agent the door
is stopped, its end awaited, and both removed, also on `noEnd` and cancel; a door that ends by itself before the agent
ends a run that did not complete `failed` (`door`); an `OrphanWatch` of the agent type does not report a door.
`cicada-sandbox`: `--listen door:8080` binds every address the name gives; a name that does not resolve, or an address
not its own, exits 2. E2E (`AgentRunDockerTest`): the suite builds a test image `e2e/images/fake-claude` from the
`claude-code` target, whose `claude` is a script that asks `door:8080/ready` over bash's `/dev/tcp` and writes the
answer to `/out`; a `claudeCode` run with that image in the test catalog ends with the door's `204` in its outputs, a
door container on the run's network and the egress network while it ran, and no container or network of the run
after.

## Breakage

- New public items: `AgentRuns::door`, `DoorContainer`. A host hosts the door type beside the container type, and an
  `OrphanWatch` of it if it watches the agent's.
- Handoff: the door's type and its prefix for the agents guide; the image target in the operations guide; the
  `cicada-agents` and `cicada-sandbox` rows of `docs/architecture.md`.

## Design review

Round 2 (`sandbox-door-container.design.2`, not yet): B1 the door's own prefix; B2 a missing egress network is retried
like other runtime errors and seen after the agent's end; B3 too big: the LLM section, the refusals and the secret store
are split into `sandbox-door-catalog`. Notes taken: the door's timeout with `END_ROOM`, `llm.missing` in the run's check
(now `sandbox-door-catalog`'s), the model in `ResolvedLlm`, the door step only with `llm` for an upgrade, the URL rule
outside the `door` feature and the catalog's findings (`sandbox-door-catalog`).

Round 1 (`sandbox-door-container.design.1`, not yet): B1 the LLM section reaches the run in `Resolved.llm`; B2 the flow
reads the secret before any container, does not wait for the door to be up, waits for the door's end after the
agent's, and a door that ends by itself fails a run that did not complete; B3 the door's key; B4 the E2E with a fake
`claude`. Notes taken: the catalog checked by the door's own check, the door's timeout and `stop_grace`, dotted rule
names and `defaultModel`, every address of the name, the requirement on one container modified.

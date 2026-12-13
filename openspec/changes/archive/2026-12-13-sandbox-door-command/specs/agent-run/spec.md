## MODIFIED Requirements

### Requirement: A Claude Code run needs a good LLM

A run SHALL, in its `check` step and whatever the policy, refuse a `claudeCode` spec when the policy's answer has no
LLM section, and SHALL check the section it has with the door's own check, refusing a bad one; for a `command` spec
without an egress profile it SHALL drop any LLM section the policy answered, unchecked, before it saves the answer,
and for a `command` spec with one it SHALL keep and check the section, whose door settings its door uses.

#### Scenario: No LLM section

- **WHEN** a `claudeCode` spec is run under a catalog without `llm`
- **THEN** the run answers `refused` with the rule `llm.missing`, and no container is created

#### Scenario: A command spec with a section

- **WHEN** a host's own policy answers a `command` spec without an egress profile with an LLM section, good or bad
- **THEN** the run is not refused, and its saved answer has no LLM section

#### Scenario: A command spec with a profile and a bad section

- **WHEN** a host's own policy answers a `command` spec with an egress profile with an LLM section whose model has no
  price
- **THEN** the run answers `refused` with the rule `llm.invalid`, and no container is created

#### Scenario: A run checked before the upgrade

- **WHEN** a run whose check was saved by a version without LLM sections is replayed
- **THEN** it is not refused, and its run file names the spec's model

#### Scenario: A host policy's bad section

- **WHEN** a host's own policy answers with an LLM section whose model has no price
- **THEN** the run answers `refused` with the rule `llm.invalid` and the cause, and no container is created

### Requirement: A Claude Code run starts its door first

A run of the `claudeCode` harness SHALL start the door in a container of its own before its agent, on the run's network
with the alias `door` and on the catalog's egress network, with `/in/door.json` and the real key as secret files read
from the secret store at create time, and SHALL stop and remove the door after its agent; a `command` run with an egress
profile SHALL start its door so too, without the LLM part and without the key, and a `command` run without one SHALL
have no door.

#### Scenario: The door before the agent

- **WHEN** a `claudeCode` run starts on the fake runtime
- **THEN** the run's journal holds the `door` step before `start`, the door container joins the run's network as `door`
  and the egress network, and its secret files hold `door.json` and the key

#### Scenario: No key in the store

- **WHEN** a `claudeCode` run has started its door
- **THEN** no request, state or journal entry of the run or its containers holds the key

#### Scenario: A missing secret

- **WHEN** the secret store has no secret of `Resolved.llm`'s key secret, the run has no secret store, or the store
  answers an error
- **THEN** the run ends `notStarted` with the reason `door` naming the secret and the error, gives its pools back, and
  no container is created

#### Scenario: A cancel before the agent

- **WHEN** a `claudeCode` run is cancelled after its door started and before its agent
- **THEN** the run stops and removes the door, and gives its pools back

#### Scenario: A door that does not end

- **WHEN** the door has not ended 2 minutes after the run sent it `Stop`
- **THEN** the run removes both containers and answers

#### Scenario: A run set up before the upgrade

- **WHEN** a run set up by a version without the door's steps is replayed with an LLM section in its journal
- **THEN** it runs without a door, as it started

#### Scenario: The door after the agent

- **WHEN** the agent of a `claudeCode` run ends, the run has no end in time, or the run is cancelled
- **THEN** the run stops the door, waits for its end, then removes the agent and the door

#### Scenario: A door that ends by itself

- **WHEN** the door ends `exited`, `failed` or `timedOut` before the run stopped it, and the agent then ends without
  completing, not `notStarted`, and in time
- **THEN** the run ends `failed` with the reason `door`, the door's code, kind, message and log tail, and the agent's
  outputs, session, usage, model and changes

#### Scenario: A command run

- **WHEN** a `command` run without an egress profile starts, also under a host's own policy that answers an LLM
  section for it
- **THEN** no door is created

#### Scenario: A command run's door

- **WHEN** a `command` run with an egress profile starts
- **THEN** its door starts before it with the profile's hosts, its secret files hold `door.json` and no key, and the
  door's file has no LLM part

#### Scenario: The same token on every turn

- **WHEN** a `claudeCode` run's flow runs again after its `secret` step
- **THEN** it reads the run token that step saved, and the door's request holds that token

#### Scenario: The door's own prefix

- **WHEN** a host runs an `OrphanWatch` of the agent type while a `claudeCode` run's door lives
- **THEN** the watch does not report the door's container, named `<prefix>door-<id>`

### Requirement: A run uses its egress profile

A run with an egress profile, Claude Code or `command`, SHALL give its door the profile's hosts, SHALL refuse with
`egress.invalid` a resolved profile its door would refuse, and SHALL report in its end the tunnels its door opened and
the names it refused; a `command` spec with a profile SHALL be refused with `egress.door` when the policy answered it
without an LLM section, whose door settings its door uses.

#### Scenario: The door gets the hosts

- **WHEN** a Claude Code run's spec names a profile
- **THEN** its door's config lists the profile's hosts

#### Scenario: A command run with a profile

- **WHEN** a `command` spec names a profile under the catalog with an LLM section
- **THEN** its door starts with the profile's hosts and no LLM part, and its end has `egress` and an `llm` with no
  request

#### Scenario: A command run with a profile and no LLM section

- **WHEN** a `command` spec names a profile and the policy answered it without an LLM section
- **THEN** it is refused with the rule `egress.door`

#### Scenario: A host's policy gives a bad profile

- **WHEN** a host's own policy resolves a profile with an entry the door refuses, or the LLM upstream's host
- **THEN** the run is refused with the rule `egress.invalid` before its door starts

#### Scenario: The end reports egress

- **WHEN** the door opened a tunnel and refused a name
- **THEN** the run's end holds one tunnel and that name's count

### Requirement: A run's end names its door's outputs

A run that asked for its door SHALL name the door's outputs' key in its end's `doorOutputs`, on every end that comes
after the door's request, so that a host that deletes a run's outputs by its end finds the door's too.

#### Scenario: A run with a door

- **WHEN** a Claude Code run with a door completes
- **THEN** its end's `doorOutputs` names `{prefix}door-<id>`, the key that holds the door's `/out/usage.json`, beside
  its `outputs`

#### Scenario: A run without a door

- **WHEN** a `command` run without an egress profile ends
- **THEN** its end has no `doorOutputs`

#### Scenario: No end in time

- **WHEN** a run with a door ends `failed` with the reason `noEnd`
- **THEN** its end's `doorOutputs` names the door's key

#### Scenario: Not started before the door

- **WHEN** a run ends `notStarted` because its permit pool did not grant
- **THEN** its end has no `doorOutputs`

#### Scenario: A container that was not made

- **WHEN** a run with a door ends `notStarted` with the reason `container`
- **THEN** its end's `doorOutputs` names the door's key

### Requirement: The agent gets the door, not the key

A run with a door, `claudeCode` or `command`, SHALL write the door's URL `http://door:8080` and the run token its
`secret` step saved into the agent's run file, and SHALL put no part of the real key in the agent's request,
environment or files.

#### Scenario: The run file names the door

- **WHEN** a `claudeCode` run with a door starts its agent, and when its flow runs again
- **THEN** the agent's `/in/run.json` names `http://door:8080` and the same token each time

#### Scenario: Through the door with the token

- **WHEN** the agent asks the door with the run token for a path the door refuses, and with another token
- **THEN** the door answers `404` to the first and `401` to the second, and the agent has no key of its own

#### Scenario: A command run's file names the door

- **WHEN** a `command` run with an egress profile starts its agent
- **THEN** the agent's `/in/run.json` names `http://door:8080` and the run token, and no part of the key is in its
  request, environment or files

#### Scenario: A request saved before the upgrade

- **WHEN** an agent's request saved without a door token is replayed
- **THEN** its run file names no door, and Claude Code starts as before

## REMOVED Requirements

### Requirement: The agent types' version is 4

**Reason**: `AGENTS_VERSION` is 5, as a `command` run's setup can ask for a door without the LLM part.

**Migration**: The requirement "The agent types' version is 5" replaces it.

## ADDED Requirements

### Requirement: The agent types' version is 5

`AGENTS_VERSION` SHALL be 5, as a `command` run's saved setup can ask for a door without the LLM part, so that nodes
whose code gives a `command` run no door stop claiming the agent run, container and door types once a node of this
version has registered.

#### Scenario: A rolling upgrade

- **WHEN** nodes with `AGENTS_VERSION` 4 and nodes with 5 run together
- **THEN** only the nodes with 5 claim the turns of the agent run, container and door types once one has registered

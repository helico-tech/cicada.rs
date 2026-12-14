# agent-run Specification

## Purpose
A host runs an agent as a durable flow: `AgentRuns` checks a `RunSpec` against its policy, takes the pools' places,
starts the runner's container, waits for its end, reads `/out` and answers one flat `RunEnd`, and gives everything back
when the run ends or is cancelled.

## Requirements

### Requirement: A run answers once with how its agent container ended

An agent run SHALL check its spec with the policy, run its agent container on its own network as its child (and, for a
`claudeCode` run, its door before it), and answer once with a `RunEnd` whose outcome follows the container's end, the
runner's `end.json` and the result checked again on the node.

#### Scenario: A completed command run

- **WHEN** a run of a `command` spec with an output schema ends with exit 0, `end.json` `completed` and a valid
  `result.json`
- **THEN** the run answers `completed` with the result, the usage, the session, the output store's key and `lastSeq`,
  and the container, keyed by the run's saved random id, is removed

#### Scenario: A refused spec

- **WHEN** the policy refuses the spec
- **THEN** the run answers `refused` with the rule, and no container is created

#### Scenario: A result the agent changed

- **WHEN** `end.json` says `completed` but `result.json` does not match the schema, holds a NUL character, or is over
  64 KiB
- **THEN** the run answers `invalidOutput`, and the run's commit succeeds

#### Scenario: No answer from the policy or the store

- **WHEN** the policy answers `Unavailable`, or the output store fails when the run reads `/out`
- **THEN** the run answers `notStarted` with the reason `policyUnavailable`, or, after three reads, `failed` with the
  reason `outputs`

#### Scenario: A reused run key

- **WHEN** a run ends, is deleted, and a new run with the same key runs whose container writes no `end.json`
- **THEN** the new run answers `failed` and reads nothing of the old run's outputs

#### Scenario: Ends of the container

- **WHEN** the container ends `failed` as `notStarted`, `timedOut`, or exits 3 with `end.json` `programFailed`
- **THEN** the run answers `notStarted`, `timedOut`, or `failed` with the reason `programFailed`

#### Scenario: No end file

- **WHEN** the container exits 6 and `/out` holds no `end.json`
- **THEN** the run answers `failed` with the reason `noEndFile`, code 6 and the log tail

#### Scenario: An end file the agent wrote

- **WHEN** the container exits 6 and `/out/end.json` says `completed`
- **THEN** the run answers `failed` with the reason `endMismatch`

#### Scenario: No end in time

- **WHEN** the container's end does not come within the time limit plus 90 minutes
- **THEN** the run answers `failed` with the reason `noEnd`, sends the container `Remove`, and gives the pools back

### Requirement: The container is a hardened child with the run's inputs

The run's container SHALL be on its run's own `internal`, `isolated` network and no other, with the resolved image,
mounts and limits, no capabilities, and `/in/run.json` with the spec's files under `/in`; the network SHALL be removed
with the container.

#### Scenario: The container's spec

- **WHEN** a run starts on the fake runtime
- **THEN** the created spec attaches the alias `agent` to the network named after the run and to no other, the job's
  networks give that network `internal` and `isolated` with the label `cicada.agent-run`, the mounts are read-only,
  with the limits, dropped capabilities and `no_new_privileges`, and the inputs hold `/in/run.json` in `RunFile`
  format 1 and each instruction, skill and input

#### Scenario: No way out

- **WHEN** a command run on Docker opens a TCP connection to a public address
- **THEN** its container is attached to its run's network and no other, the connection fails, and after the run the
  network is gone

#### Scenario: A run saved before the upgrade

- **WHEN** a node of this version takes over a run whose container request was saved without a network
- **THEN** the container keeps no network, and no network is ensured or removed

### Requirement: Pools and cancel

A run with pools SHALL hold a permit and a place for the container's life and pin it to the place's node, with the
pools saved in its journal at its start; a cancelled run SHALL stop its container and give both back after its end.

#### Scenario: A placed run

- **WHEN** a host gives a permit pool and a placement pool
- **THEN** the container is pinned to the granted node, and the permit and place are given back after its removal

#### Scenario: A refused pool

- **WHEN** the permit pool refuses the run
- **THEN** the run answers `notStarted`, and no container is created

#### Scenario: Pools added while a run waits

- **WHEN** a host restarts with pools while a run without pools waits for its container
- **THEN** that run goes on without pools and answers as before

#### Scenario: A cancelled run

- **WHEN** a running run is cancelled
- **THEN** its container gets `Stop`, the place and permit are given back only after its end, and the run ends
  cancelled

#### Scenario: A cancel whose container never ends

- **WHEN** a run is cancelled and its container's end does not come within the time limit plus 90 minutes
- **THEN** the cleanup sends `Remove`, gives the pools back, and the run ends cancelled

### Requirement: A run's transcript can be read while it works and after

`AgentRuns` SHALL store every stdout line of its agent containers but `delta` events, through the container actor and
its archiver, and SHALL give a reader of a run's event lines from a `seq` on, each `seq` once and in order: from
`/out/transcript.jsonl` once the run has ended, else from the store and then, on the run's node, from a follow of the
container from the store's cursor, or elsewhere from the store again until the run ends.

#### Scenario: Live on the run's node

- **WHEN** a viewer reads a running run's transcript on its node and the agent writes an event
- **THEN** the viewer gets the event line from the follow before the archiver's next round, and no line between the
  store and the follow is lost

#### Scenario: Late viewer

- **WHEN** a viewer reads a run's transcript from `seq` 1 after the run ended
- **THEN** it gets every event of `/out/transcript.jsonl` in `seq` order, whole and without `delta`, and the stream
  ends

#### Scenario: Another node

- **WHEN** a viewer reads a running run's transcript on a node that does not run it
- **THEN** it gets the stored lines, then later ones as the archiver stores them, and the stream ends after the run

#### Scenario: No delta in the store

- **WHEN** a run writes `delta` events and ends
- **THEN** the output store's log of its container holds none of them, whether or not the host runs the archiver

#### Scenario: A host without placement

- **WHEN** a host runs agent containers without placement and a viewer reads a running run's transcript
- **THEN** the viewer follows the container, as on the run's node

#### Scenario: A container that is not running yet

- **WHEN** a viewer on the run's node reads a run whose image is still pulling or whose container is `Created`
- **THEN** the stream waits and follows the container once it runs, and does not end while the run runs

#### Scenario: A follow that ends while the container runs

- **WHEN** a follow ends and the container still runs
- **THEN** the reader follows again from its last cursor and gives each `seq` once

#### Scenario: An ended run without its transcript file

- **WHEN** a run ended without `/out/transcript.jsonl` in the store
- **THEN** the reader gives the events of the stored log, skipping a line that does not parse, and the stream ends

#### Scenario: Absent and refused runs

- **WHEN** a viewer reads an absent run, or a run that ended refused without a container
- **THEN** the reader answers `None` for the first and an empty stream for the second

#### Scenario: A run waiting for its container

- **WHEN** a viewer reads a run that waits for a permit, before its container exists
- **THEN** the stream waits, and gives the events once the container runs

#### Scenario: The container ends during a broken follow

- **WHEN** a follow stops on an error and the container's actor has ended by the time the reader looks
- **THEN** the reader gives the lines after its last `seq` from `/out/transcript.jsonl` or the stored log, and the
  stream ends without losing any

#### Scenario: Errors

- **WHEN** the store answers `Unavailable` five times in a row and then answers
- **THEN** the stream goes on; a sixth in a row, or an error of another kind, is its last item

#### Scenario: Too many viewers

- **WHEN** 33 viewers read running runs on their node at once
- **THEN** 32 follow their containers and the 33rd reads the store as on another node

#### Scenario: A log stored by an older node

- **WHEN** the stored log holds `delta` events and stderr lines
- **THEN** the reader gives neither

### Requirement: A run's transcript over HTTP

`AgentRuns::transcript_router` SHALL serve `GET /agent-runs/{type}/{key}/transcript` as
Server-Sent Events: each event with its `seq` as `id`, from `from` or after `Last-Event-ID`, then `end` at the
transcript's end, or `failed` when the reader or the run's lookup fails. A `failed` event SHALL name only the kind of
failure, never the error's own text, and the route SHALL log the error with the run's type and address.

#### Scenario: A late viewer

- **WHEN** a client asks for an ended run's transcript from `seq` 1
- **THEN** it gets every event with its `seq` as `id`, then `end`, and the response ends

#### Scenario: Resuming

- **WHEN** a client connects again with `Last-Event-ID: 7`
- **THEN** the first event it gets is the one after `seq` 7

#### Scenario: A running run

- **WHEN** a client follows a running run's transcript and the agent writes an event
- **THEN** the event arrives on the open stream

#### Scenario: An absent run

- **WHEN** a client asks for a run that does not exist
- **THEN** the answer is 404

#### Scenario: A reader error

- **WHEN** the reader's stream ends with an error of the output store whose text names the store's bucket
- **THEN** the client gets `failed` with `{"message": "the output store failed; see the node's log"}`, the response
  ends, and the node's log holds the error's text with the run's type and address

#### Scenario: The lookup fails

- **WHEN** the store answers `Unavailable` while the route looks up the run
- **THEN** the answer is 200 with one `failed` event, `{"message": "the actors' store failed; see the node's log"}`,
  the response ends, and the node's log holds the error with the run's address

#### Scenario: Bad numbers

- **WHEN** `from` or `Last-Event-ID` is not a whole number
- **THEN** the answer is 400

#### Scenario: A key the run type refuses

- **WHEN** a client asks for the transcript of the key `.`, or of a key that does not decode such as `%FF`
- **THEN** the answer is 404 with the problem type `not-found`

#### Scenario: A client that goes away

- **WHEN** a client following a running run's transcript on its node closes the response
- **THEN** the reader is dropped and its follow place is free for another viewer

#### Scenario: An encoded key

- **WHEN** a run's key holds `/` and the client asks with it percent-encoded once
- **THEN** the route finds the run, as `/actors/{type}/{key}` would

### Requirement: A run that asks gives back its changes

A run that asks for changes SHALL copy its `/out` with `maxBytes` plus 64 KiB of room beyond `outputBytes` and two
more entries, and SHALL answer the runner's `changes` in its `RunEnd` only from an end it trusts: the container
exited, the end matched its exit, and the run ended `completed`, `invalidOutput`, or `failed` with the reason
`programFailed`.

#### Scenario: The changes in the answer

- **WHEN** a run that asked for changes completes with `changes` in its `end.json`
- **THEN** its `RunEnd` holds them, with a patch the output store does not hold reported `lost`

#### Scenario: A forged record

- **WHEN** the agent writes an `end.json` with `changes` and the run is stopped
- **THEN** the run's `RunEnd` has no `changes`

#### Scenario: Room for the patch

- **WHEN** a run that asked for changes fills `outputBytes` and the entry limit with its own files and writes a patch
  under `maxBytes`
- **THEN** the patch and `end.json` are both copied into the output store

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

### Requirement: Secrets come from a secret store

A secret store SHALL answer a secret by its name; the folder store SHALL read the file of that name in its folder,
answer none for a missing file, refuse a name outside `[A-Za-z0-9._-]` or `.` and `..`, and a secret SHALL never print
its bytes.

#### Scenario: A missing secret file

- **WHEN** the folder store is asked for a name with no file in its folder
- **THEN** it answers none

#### Scenario: A bad name

- **WHEN** the folder store is asked for `../key`
- **THEN** it answers an error, and reads no file

#### Scenario: A secret in a log

- **WHEN** a secret is formatted with `Debug`
- **THEN** the text is `Secret(..)`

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

### Requirement: A run reports what its door counted

A run with a door SHALL read the door's `usage.json` after the door's end into its end, and SHALL end `budgetExceeded`,
with every field of the end it replaces but its reason, when the door refused for the budget and the run would
otherwise end `failed` with the reason `programFailed`, or `invalidOutput`; every other end SHALL keep its outcome and
reason; a missing or unreadable file SHALL leave the end as it would be, without the door's usage.

#### Scenario: A spent budget

- **WHEN** the agent's program fails after its door refused a request for the budget
- **THEN** the run ends `budgetExceeded` with no reason, the agent's code, log tail, outputs and changes, and the
  door's usage

#### Scenario: Another failure past the budget

- **WHEN** the agent's container runs out of memory after its door refused a request for the budget
- **THEN** the run ends `failed` with the reason `container`, and the door's usage says `budgetExceeded`

#### Scenario: A completed run past its budget

- **WHEN** the agent completes after its door refused a request for the budget
- **THEN** the run ends `completed` with its result and the door's usage, which says `budgetExceeded`

#### Scenario: No usage file

- **WHEN** the door's outputs hold no readable `usage.json`
- **THEN** the run ends as it would, without the door's usage

#### Scenario: A run set up before the usage

- **WHEN** a run set up by a version without the usage read is replayed
- **THEN** it ends without reading the door's usage, as it started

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

### Requirement: A run checks its resolved tools again

A `claudeCode` run SHALL check the servers and tools its policy resolved with the catalog's rules, the reserved name
`app` included, and SHALL refuse a bad one with `tool.invalid` before its door starts. A `command` run SHALL drop the
servers and the app section its policy resolved, unchecked, before its check is saved, keeping the marks the policy
gave, so its door serves no tools and its secret step reads no tool's secret.

#### Scenario: A host's policy gives a bad server

- **WHEN** a host's own policy resolves, for a `claudeCode` spec, a server named `app`, or one whose URL the door
  would refuse
- **THEN** the run is refused with the rule `tool.invalid` before its door starts

#### Scenario: A host's policy gives a command run tools

- **WHEN** a host's own policy answers a `command` spec with an egress profile with an MCP server and an app section
- **THEN** the run's saved check has neither, its door's request has no `mcp`, and its secret step reads no secret of
  that server or of the app

#### Scenario: A command run's bad server

- **WHEN** a host's own policy resolves a server named `app` for a `command` spec
- **THEN** the run's check passes with no server and no app section saved

### Requirement: A node serves the app's tools

A host SHALL be able to merge a route that serves a tool provider's tools as MCP over HTTP for one run at a time,
named in the route's path; the route SHALL check its bearer against the secret the host names, trimmed, SHALL call
the provider with the run's address, and SHALL answer a provider's error as a tool error.

#### Scenario: A call

- **WHEN** the door calls `lookup` on the route of the run `agent-run/r1` with the right bearer
- **THEN** the provider gets the call with the run `agent-run/r1`, and its value comes back as the tool's result

#### Scenario: A provider's error

- **WHEN** the provider answers a call with an error
- **THEN** the route answers the call with `isError: true` and the error's text

#### Scenario: A wrong bearer

- **WHEN** a request to the route has no bearer, or one that is not the secret
- **THEN** the route answers `401` and calls nothing

#### Scenario: No usable secret

- **WHEN** the secret store fails, has no such secret, or holds one under 32 characters
- **THEN** the route answers `503`, logs the cause without the value, and calls nothing

### Requirement: A run can read an earlier run's outputs

A run SHALL record itself under its outputs' key once its check resolves, and SHALL start with a stored input only when
the referenced key has the runs' prefix and that record, lists the file, and the stored inputs fit `inputBytes`; the
file SHALL be copied to `/in/<name>` before the program starts, and SHALL bring the `private` and `untrusted` marks
of the run that made it, which the trifecta rule judges with the run's own.

#### Scenario: One run feeds the next

- **WHEN** a run writes `/out/result.json` and a second run names it as the stored input `prev.json`
- **THEN** the second run's program reads the file at `/in/prev.json`

#### Scenario: Not an agent run's outputs

- **WHEN** a stored input names a key without the runs' prefix, or one without the run's record
- **THEN** the run is refused with `input.outputs` and no container is made

#### Scenario: A file that is not there

- **WHEN** a stored input names a path the key's listing does not have
- **THEN** the run is refused with `input.missing`

#### Scenario: Too large

- **WHEN** the stored inputs add up to more than the run's `inputBytes`
- **THEN** the run is refused with `input.size`

#### Scenario: Over the author's maximum

- **WHEN** a spec asks for an `inputBytes` over the author's maximum in the catalog
- **THEN** the run is refused with `limits.input`

#### Scenario: The store cannot answer

- **WHEN** the output store fails while the run checks its stored inputs or writes its record
- **THEN** the run ends `notStarted` with the reason `outputsUnavailable`

#### Scenario: The producer's marks

- **WHEN** a run with a mount marked `private` writes `/out/result.json`, and a second run whose profile is marked
  `untrusted` and `exit` names it as a stored input
- **THEN** the second run is refused with `trifecta`, naming the part `input <name>` of the stored input

#### Scenario: A record it cannot read

- **WHEN** a stored input names a key whose `/cicada/run.json` is over 64 KiB, does not parse, or has another format
- **THEN** the run is refused with `input.outputs`

#### Scenario: Marks along a chain

- **WHEN** a first run with a mount marked `private` writes a file, a second run names it as the stored input `a`
  and writes a file, and a third run names that as the stored input `b`
- **THEN** the third run's `private` mark holds the part `input b`, and the second run's record its own and `input a`

#### Scenario: No way out passes along

- **WHEN** a run whose profile is marked `exit` writes a file and a second run names it as a stored input
- **THEN** the second run gets no `exit` part from it

### Requirement: A run uses its tools

A run with tools SHALL read each server's credential from the host's secret store before its pools and SHALL end
`notStarted` with the reason `door` when one is missing; it SHALL give its door the servers, their tools and each
credential as a secret file, never in its journal, and SHALL report in its end the calls and errors per tool.

#### Scenario: The door gets the servers

- **WHEN** a Claude Code run's spec asks for `github/create_issue` and the node's secret store holds GitHub's secret
- **THEN** the door's config names the server with that tool and its credential file, which holds the secret

#### Scenario: A missing credential

- **WHEN** the secret store does not hold a server's secret
- **THEN** the run ends `notStarted` with the reason `door`, naming the secret, before it takes a pool's permit

#### Scenario: The end reports the calls

- **WHEN** the door's usage counts two calls of `github/create_issue`, one a tool error
- **THEN** the run's end holds two calls and one error for that tool

#### Scenario: A server without a secret

- **WHEN** the run's server has no secret in the catalog
- **THEN** the door's config names it without a credential file, and the run reads no secret for it

### Requirement: A run gives its door the app's tools

A `claudeCode` run whose policy holds the app's tools SHALL give its door the server `app` at the route of the run's
own address, with the app's secret as its credential, and its check SHALL refuse with `tool.invalid` an app section
that breaks the catalog's rules. A `command` run SHALL drop the app section its policy holds, unchecked, before its
check is saved.

#### Scenario: The app's server

- **WHEN** a run of `agent-run/r1` may call `app/lookup` and the catalog's app URL is `http://node:8080/`
- **THEN** the door's config names `app` at `http://node:8080/agent-runs/agent-run/r1/mcp` with the tool `lookup`

#### Scenario: A host policy's bad app section

- **WHEN** a host's own policy gives a `claudeCode` spec's run an app section without a secret, or with a URL that has
  a query
- **THEN** the run ends at its check with `tool.invalid`, before any container

### Requirement: An actor answers a tool

The ready-made tool provider SHALL send each call of a tool to the actor the host's closure names, with a reply route
to an inbox actor of the call's own, SHALL answer the first reply as the tool's result or error, and SHALL answer a
tool error when no reply comes within the tool's limit; an inbox SHALL keep its first reply, ignore later ones, and
stop itself after the limit and ten minutes. The provider SHALL create a call's inbox and send it its expiry so that a
dropped request cannot leave the one without the other, and SHALL say in the tool error when the limit passed while it
could not read the inbox.

#### Scenario: A reply

- **WHEN** the agent calls `lookup` and the target replies `{"type": "result", "value": {"status": "shipped"}}`
  within the limit
- **THEN** the tool's result is `{"status": "shipped"}`

#### Scenario: An error reply

- **WHEN** the target replies `{"type": "error", "message": "no such order"}`
- **THEN** the agent gets a tool error with the text `no such order`

#### Scenario: No reply

- **WHEN** the target does not reply within the tool's limit of 30 seconds
- **THEN** the agent gets a tool error saying no answer came within 30 seconds, and the inbox stops itself ten
  minutes later

#### Scenario: A late reply

- **WHEN** the target replies after the limit passed, or replies a second time
- **THEN** the call's answer does not change: a second reply is ignored, a late reply that is the inbox's first is
  kept in its state but not read, as the call has ended, and the inbox stops itself at its expiry

#### Scenario: A reply after the expiry

- **WHEN** the target replies after the inbox stopped itself
- **THEN** the target's turn fails, as a send to an absent actor does, and the rustdoc tells targets to reply from a
  turn of their own when their work must stand

#### Scenario: An inbox without its expiry

- **WHEN** the delayed `expire` send to a new inbox fails
- **THEN** the inbox is deleted, the cause is logged, and the agent gets a tool error

#### Scenario: A request dropped while its inbox is made

- **WHEN** the request of a call is dropped after its inbox is created and before its expiry is sent (the door's
  connection closes)
- **THEN** the inbox still gets its expiry and stops itself after the limit and ten minutes

#### Scenario: An inbox that cannot be read

- **WHEN** the limit passes while the last read of the call's inbox failed, or its state could not be decoded
- **THEN** the agent gets a tool error saying the call's inbox could not be read and pointing to the node's log, not
  that no answer came

### Requirement: A run that does not start leaves no record

A run that ends `notStarted` after its check wrote its record and before it asked for its agent container, or whose
cleanup runs before it asked for it, SHALL remove the record as the last step of that path and of its cleanup; when
the store fails to remove it, a `notStarted` end SHALL name the outputs' key in `outputs`, and the failure SHALL be
logged.

#### Scenario: A pool that does not grant

- **WHEN** a run's check resolves and its permit pool answers that it does not grant
- **THEN** the run ends `notStarted` with the reason `pool`, its outputs' key holds no file, and its end has no
  `outputs`

#### Scenario: A missing secret

- **WHEN** a run's check resolves and the secret of its door is missing
- **THEN** the run ends `notStarted` with the reason `door`, its outputs' key holds no file, and its end has no
  `outputs`

#### Scenario: Failed for good before its container

- **WHEN** a run's main code fails for good after its check and before it asked for its container
- **THEN** its cleanup removes the record, and its outputs' key holds no file

#### Scenario: The store cannot remove it

- **WHEN** a run's placement pool does not grant and the output store fails to remove the record
- **THEN** the run ends `notStarted` with the reason `pool`, its end's `outputs` names the key, and the node logs the
  store's error

#### Scenario: Cancelled while it waits for a permit

- **WHEN** a run whose check resolved is cancelled while it waits for its permit
- **THEN** its cleanup gives the pools back and then removes the record, and its outputs' key holds no file

#### Scenario: Cancelled between its door and its container

- **WHEN** a run is cancelled after it asked for its door and before it asked for its agent container
- **THEN** its cleanup stops and removes the door, and removes the record

#### Scenario: The store cannot remove it on a cancel

- **WHEN** a run is cancelled while it waits for its permit and the output store fails to remove the record
- **THEN** the run ends cancelled, and the node logs the store's error with the run's address

#### Scenario: A run that started

- **WHEN** a run is cancelled after it asked for its agent container
- **THEN** its cleanup leaves the record, which goes with the container's outputs as today

### Requirement: A container that was not made names its outputs

A `notStarted` end whose agent container was not made, and one whose output store could not answer while the run
checked or wrote its record (`outputsUnavailable`), SHALL name the outputs' key in `outputs`.

#### Scenario: A container that is not made

- **WHEN** a run's container cannot be created
- **THEN** the run ends `notStarted` with the reason `container`, and its end's `outputs` names the key, which still
  holds the record

#### Scenario: The store cannot answer the check

- **WHEN** the output store fails while the run writes its record
- **THEN** the run ends `notStarted` with the reason `outputsUnavailable`, and its end's `outputs` names the key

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

### Requirement: The agent types' version is 5

`AGENTS_VERSION` SHALL be 5, as a `command` run's saved setup can ask for a door without the LLM part, so that nodes
whose code gives a `command` run no door stop claiming the agent run, container and door types once a node of this
version has registered.

#### Scenario: A rolling upgrade

- **WHEN** nodes with `AGENTS_VERSION` 4 and nodes with 5 run together
- **THEN** only the nodes with 5 claim the turns of the agent run, container and door types once one has registered

### Requirement: Transcript retry limits cover the whole read attempt

The reader SHALL keep consecutive failures across successful preliminary lookups. Reading new
stored or followed lines or completing a stored-only poll SHALL reset the count. The sixth
consecutive failure SHALL release any follow slot and end the stream with the error.

#### Scenario: An ended run has no file and its log is unavailable

- **WHEN** the file is absent on every check and the fallback log fails five times then answers
- **THEN** the reader waits 1, 2, 4, 8 and 16 seconds and delivers the log once
- **AND** if the sixth read fails instead the reader ends with that error and HTTP gives failed without end

#### Scenario: The initial follow cannot open

- **WHEN** the log cursor succeeds but the initial follow fails six times with DaemonUnavailable with no intervening lines
- **THEN** the sixth failure ends the stream and frees its slot even if the viewer retains the stream

#### Scenario: The reader advances during recovery

- **WHEN** a followed or stored line advances the cursor between two sets of five retryable failures
- **THEN** the next failure after the line waits one second and both sets can recover without duplicating events

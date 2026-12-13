# agent-spec Specification

## Purpose
The agent run's spec and its check (ADR 0097, parts 1 and 2): `RunSpec`, plain JSON an author writes with catalog
names only, its own check, and the `Catalog` policy that resolves its image, mounts and limits for an author or refuses
it with a named rule.

## Requirements

### Requirement: A run spec is plain JSON that checks itself

A `RunSpec` SHALL be camelCase JSON that fails to parse with an unknown field, and its check SHALL answer the first
refusal, with a fixed rule name, for a spec over 256 KiB, with a NUL character or nested too deep, a bad or reserved
name, a bad skill, an empty command, a bad commit, an unknown checkout mount or an output schema that does not
compile.

#### Scenario: A command spec round-trips

- **WHEN** the spec with a `command` harness, an image, a prompt and an input is written as JSON and read back
- **THEN** it equals the original, and its JSON matches the fixed sample in the tests

#### Scenario: An unknown field

- **WHEN** a spec's JSON has a field `imageRef`
- **THEN** it fails to parse

#### Scenario: Bad names

- **WHEN** a spec has an input named `../etc/passwd`, an input named `run.json`, or an instruction named `NOTES.txt`
- **THEN** the check refuses with `input.name`, `input.reserved` or `instruction.name`, and the message names the item

#### Scenario: Bad skills

- **WHEN** a spec has a skill named `my skill`, a skill with the files `SKILL.md`, `a` and `a/b`, or a skill without
  `SKILL.md`
- **THEN** the check refuses with `skill.name`, `skill.path` or `skill.path`

#### Scenario: Too much

- **WHEN** a spec's JSON is over 256 KiB, has a NUL character in an input's key, or has an output schema nested 40
  deep
- **THEN** the check refuses with `spec.size`, `spec.text` or `spec.depth`

#### Scenario: A bad command or checkout

- **WHEN** a spec has an empty `argv`, a commit `xyz`, or a checkout on a mount it does not list
- **THEN** the check refuses with `harness.argv`, `checkout.commit` or `checkout.mount`

#### Scenario: A schema that does not compile

- **WHEN** a spec's output schema is `{"type": 7}`
- **THEN** the check refuses with `schema.invalid`

### Requirement: The catalog resolves a spec for its author

The ready-made `Catalog` SHALL resolve a spec's image, mounts, checkout and limits from its config, and SHALL refuse an
unknown name, or a limit over the author's maximum or under its floor, with the rule that failed.

#### Scenario: A resolved spec

- **WHEN** a spec names a known image and mount and asks for no limits
- **THEN** the catalog answers with the image's reference, the mount read-only at its target, and the default limits

#### Scenario: Unknown names

- **WHEN** a spec names an image, or a mount, the catalog does not list
- **THEN** the catalog refuses with `image.unknown` or `mount.unknown`

#### Scenario: A limit of zero

- **WHEN** a spec asks for `memoryBytes` 0 or `cpuMillis` 0
- **THEN** the catalog refuses with `limits.memory` or `limits.cpu`

#### Scenario: A limit per group

- **WHEN** a spec asks for 4 hours, the catalog's maximum is 2 hours and the author's group `admins` allows 8
- **THEN** an author in `admins` is resolved with 4 hours, and one without that group is refused with `limits.time`

#### Scenario: A group that lowers a limit

- **WHEN** the default time is 30 minutes and the author's only group `guests` has a maximum of 10
- **THEN** a spec that sets no time is resolved with 10 minutes

#### Scenario: A bad catalog

- **WHEN** a catalog's mount target is `/out/x`, `/`, `/tmp` or inside another mount's target, a default is over its
  maximum, or a maximum `memoryBytes` is 1 MiB
- **THEN** `Catalog::new` fails and names the entry

### Requirement: The catalog names an image's runtime

An image of the agents' catalog MAY name an OCI runtime, which SHALL be set on that run's agent container; a spec
SHALL NOT name one.

#### Scenario: An image under runsc

- **WHEN** the catalog's image names the runtime `runsc` and a run uses it
- **THEN** the agent container's spec has the runtime `runsc`

#### Scenario: A malformed runtime in the catalog

- **WHEN** the catalog's image names the runtime `run sc`
- **THEN** building the catalog fails with a `CatalogError` naming the image

#### Scenario: A spec that names a runtime

- **WHEN** a run spec has a field `runtime`
- **THEN** it is refused as a field the spec does not know

### Requirement: A spec asks for changes only with a checkout

A `RunSpec` with `changes: true` SHALL be refused with `changes.checkout` when it has no checkout.

#### Scenario: Changes without a checkout

- **WHEN** a spec sets `changes: true` and no checkout
- **THEN** its check refuses it with `changes.checkout`

### Requirement: The catalog gives the LLM

The catalog SHALL hold an optional LLM section (the door's own image, upstream, key secret, egress network, models with
prices, default model, betas, budget and door limits), checked when the catalog is made by the door's own check of the
`door.json` it gives, and carried to the run in `Resolved.llm` with every model's prices and the model the agent runs; a
spec whose `model` is not one of its models SHALL be refused, and a spec without a model SHALL run the default model;
the catalog SHALL answer its section for a `claudeCode` spec and for a `command` spec with an egress profile, resolved
as for a spec without a model or budget, and none for a `command` spec without one.

#### Scenario: An unlisted model

- **WHEN** a `claudeCode` spec names a model that is not a key of the catalog's `models`
- **THEN** it is refused with the rule `llm.model`

#### Scenario: No model in the spec

- **WHEN** a `claudeCode` spec names no model
- **THEN** its `Resolved.llm` and its run file name the catalog's `defaultModel`

#### Scenario: A bad LLM section

- **WHEN** the catalog's `llm` has no model, a model's `contextTokens` of 0, a budget of 0, a key secret's name the
  folder store refuses, an egress network's name Docker refuses, a `defaultModel` that is not one of its models, door
  limits under their floors, or an upstream the door's URL rule refuses
- **THEN** making the catalog fails with the cause

#### Scenario: Exact amounts

- **WHEN** a price of the catalog has 6 decimal places, and `Resolved` is written to the journal and read back
- **THEN** the price is the same number of micro-dollars

#### Scenario: A command spec

- **WHEN** a `command` spec with an egress profile, and one without, are checked by a catalog with an LLM section
- **THEN** the first's `Resolved.llm` holds the section with the `defaultModel` and the default budget, and the
  second's has none

### Requirement: A run's budget

A `claudeCode` spec SHALL take an optional budget in USD with at most 6 decimal places; the catalog SHALL refuse a
budget of 0, one above its LLM section's `max`, or above its `default` when it has no `max`, SHALL refuse to load with a
`max` below its `default`, and SHALL give the run the spec's budget, or the `default` without one.

#### Scenario: A budget within the maximum

- **WHEN** a `claudeCode` spec asks a budget of 2.5 under a catalog whose budget `max` is 10
- **THEN** the run's door gets a budget of 2.5

#### Scenario: A budget above the maximum

- **WHEN** a `claudeCode` spec asks a budget above the catalog's `max`, or above its `default` without a `max`
- **THEN** it is refused with the rule `llm.budget`

#### Scenario: A budget of 0

- **WHEN** a `claudeCode` spec asks a budget of 0
- **THEN** it is refused with the rule `llm.budget`

#### Scenario: A maximum below the default

- **WHEN** the catalog's LLM budget has a `max` below its `default`
- **THEN** making the catalog fails with the cause

### Requirement: A run's egress profile

A spec SHALL name at most one egress profile of the catalog; the catalog SHALL refuse an unknown one with
`egress.unknown`, SHALL check each profile's hosts when it is made and refuse a profile that lists the LLM upstream's
host on any port, and SHALL give the run the profile's hosts.

#### Scenario: A known profile

- **WHEN** a spec names the profile `registries` of the catalog
- **THEN** the resolved run holds that profile's hosts

#### Scenario: An unknown profile

- **WHEN** a spec names a profile the catalog does not have
- **THEN** it is refused with the rule `egress.unknown`

#### Scenario: A bad profile

- **WHEN** a profile has no host, a host its door would refuse, or the LLM upstream's host
- **THEN** making the catalog fails with the cause

### Requirement: The trifecta rule

The catalog SHALL refuse with `trifecta`, for every author, a spec whose mounts and egress profile together bring
`private`, `untrusted` and `exit`; a mount SHALL count as `private` and a profile as `untrusted` and `exit` unless the
catalog marks them otherwise, a profile with an entry that allows private addresses SHALL count as `private` too unless
the catalog marks it otherwise, a profile SHALL always count as `exit`, and the resolved run SHALL hold the marks and
the parts that brought them.

#### Scenario: Private data and a way out

- **WHEN** a spec names a mount and a profile with their default marks
- **THEN** it is refused with the rule `trifecta`, naming the mount and the profile

#### Scenario: A mount marked public

- **WHEN** the mount is marked with no marks and the spec names it with a profile
- **THEN** the spec resolves

#### Scenario: A profile is always a way out

- **WHEN** a profile is marked with no marks and a spec names it with a private mount and a mount marked `untrusted`
- **THEN** it is refused with the rule `trifecta`, the profile counting as `exit`

#### Scenario: A profile that reaches private addresses

- **WHEN** a spec names, with no mount, a profile whose entry allows private addresses and that has its default marks
- **THEN** it is refused with the rule `trifecta`

### Requirement: A run's server tools

A `claudeCode` spec SHALL ask for server tools by the names of the catalog's LLM section; the catalog SHALL refuse an
unknown one with `llm.serverTool`, SHALL give the run's door their type prefixes, and SHALL count their marks in the
trifecta rule, each server tool counting as an `exit` and, unless the catalog marks it otherwise, as `untrusted`.

#### Scenario: A server tool the catalog names

- **WHEN** a `claudeCode` spec asks for `web_search` and the catalog names it
- **THEN** the run's door lets `web_search` server tools through

#### Scenario: An unknown server tool

- **WHEN** a `claudeCode` spec asks for a server tool the catalog does not name
- **THEN** it is refused with the rule `llm.serverTool`

#### Scenario: A server tool with private data

- **WHEN** a spec asks for `web_search` with its default marks and names a mount with its default marks
- **THEN** it is refused with the rule `trifecta`, naming the mount and the server tool

#### Scenario: A bad server tool in the catalog

- **WHEN** the catalog's LLM section has a server tool key with an upper-case letter, or `web` beside `web_search`
- **THEN** making the catalog fails with the cause

#### Scenario: A host's policy gives a bad server tool

- **WHEN** a host's own policy resolves a server tool name the key rule refuses
- **THEN** the run is refused with the rule `llm.invalid` before its door starts

### Requirement: A run's tools from MCP servers

A spec SHALL ask for tools of the catalog's MCP servers by `<server>/<tool>`; the spec's own check SHALL refuse a bad
name with `tool.name` and a `command` spec's tools with `tool.harness`; the catalog SHALL refuse to load a server it
cannot check or a tool without marks, SHALL refuse a server or tool it does not list with `tool.unknown`, SHALL count
each tool's marks in the trifecta rule, and the resolved run SHALL hold the servers and their tools.

#### Scenario: A listed tool

- **WHEN** a spec asks for `github/create_issue`, which the catalog lists and marks `[untrusted, exit]`
- **THEN** the resolved run holds the server `github` with that tool

#### Scenario: A bad tool name

- **WHEN** a spec asks for a tool named `github` or `github/create issue`
- **THEN** it is refused with the rule `tool.name`

#### Scenario: An unknown tool

- **WHEN** a spec asks for a tool or a server the catalog does not list
- **THEN** it is refused with the rule `tool.unknown`

#### Scenario: A tool that brings all three

- **WHEN** a spec asks for a tool the catalog marks `private`, `untrusted` and `exit`
- **THEN** it is refused with the rule `trifecta`, naming the tool

#### Scenario: A bad server

- **WHEN** the catalog has a server named `app`, a bad URL or secret name, no tools, a bad tool name, a tool whose
  `mcp__door__<server>__<tool>` is over 64 characters, or a tool without marks
- **THEN** making the catalog fails with the cause

#### Scenario: A command run with tools

- **WHEN** a `command` spec asks for a tool
- **THEN** it is refused with the rule `tool.harness`

### Requirement: A spec can name stored inputs

A `RunSpec` SHALL accept `storedInputs`, each a name in `/in` and a reference `{outputs, path}` to a file of an earlier
run's `/out`, and its own check SHALL refuse a name that breaks the input rules or is also in `inputs`, an `outputs`
that is not a container name, a path that is not 1 to 8 names joined by `/`, and more than 16 stored inputs.

#### Scenario: A stored input that names an input twice

- **WHEN** a spec has the input `task.json` and the stored input `task.json`
- **THEN** its check refuses it with `input.name`

#### Scenario: A path that leaves /out

- **WHEN** a stored input's path is `../secret`
- **THEN** the check refuses it with `input.path`

### Requirement: The catalog names the app's tools

The catalog SHALL read an optional `app` section with the URL of the node's tool route, which MAY be plain HTTP, a
required secret and the app's tools with their marks, SHALL resolve a spec's `app/<tool>` from it, and SHALL refuse
with `tool.unknown` an app tool it does not list.

#### Scenario: An app tool

- **WHEN** the catalog's `app` section lists `lookup` with the mark `private` and a spec asks for `app/lookup`
- **THEN** the run's policy holds the app's server with `lookup`, and the mark `private` among the run's marks

#### Scenario: No secret

- **WHEN** the catalog's `app` section has no secret
- **THEN** the catalog fails to load, naming the section

#### Scenario: An app tool the catalog does not list

- **WHEN** a spec asks for `app/delete`, and the catalog's `app` section does not list it, or the catalog has no `app`
  section
- **THEN** the run is refused with `tool.unknown`

### Requirement: A Claude Code spec's effort

A `claudeCode` spec SHALL take an optional `effort`, one of `low`, `medium`, `high`, `xhigh` and `max`, and the run
SHALL give it to Claude Code; without it, Claude Code's own default.

#### Scenario: An effort

- **WHEN** a `claudeCode` spec names `effort` `high`
- **THEN** its run file's harness names `effort` `high`

#### Scenario: No effort

- **WHEN** a `claudeCode` spec names no `effort`
- **THEN** its run file's harness has no `effort`, as before

#### Scenario: A level Claude Code does not take

- **WHEN** a spec names `effort` `extreme`
- **THEN** the spec does not parse, naming the levels

### Requirement: The LLM section's kind of secret

The catalog's LLM section SHALL take an optional `keyKind`, `apiKey` (the default) or `oauthToken`, carried to the run
in `Resolved.llm` and to the door's file, where it is written only when it is `oauthToken`.

#### Scenario: A subscription's token

- **WHEN** the catalog's LLM section names `keyKind` `oauthToken`
- **THEN** a Claude Code run's door's file names `keyKind` `oauthToken`

#### Scenario: No kind

- **WHEN** the catalog's LLM section names no `keyKind`
- **THEN** the door's file has no `keyKind`, as before

#### Scenario: Another kind

- **WHEN** the catalog's LLM section names `keyKind` `password`
- **THEN** making the catalog fails, naming the kinds

### Requirement: The catalog's prices name their step

A model's prices in the catalog's LLM section MAY name `above` (`tokens` and the five token prices), which the
catalog SHALL carry to the run and to the door's file, and SHALL refuse, by the door's own check, a step the door
refuses.

#### Scenario: Haiku's step

- **WHEN** the catalog prices `claude-haiku-5-5` with `above = { tokens = 100000, input = 0.5, … }`
- **THEN** a run on that model has a door whose file names the step

#### Scenario: A step that is no step

- **WHEN** a step's `tokens` is at least the model's `contextTokens`, or its `input` is lower than the model's
- **THEN** making the catalog fails, naming the model and `above`

# Design

A run has a door only when it is a `claudeCode` run with the catalog's LLM section (`door_llm` in
`crates/cicada-agents/src/run.rs`), and `RunSpec::check` refuses an egress profile on a `command` spec
(`egress.harness`). The runner already points the program's proxy variables at the door "whatever the harness"
(`proxy_env` in `crates/cicada-sandbox/src/runner.rs`), and the door's proxy needs no LLM. Factory's `command` runs need
named hosts (OSV-Scanner's `api.osv.dev`, `registry.npmjs.org`). Version: the unreleased minor after 0.38.1, 0.39.0.

## Decisions

1. **The door's LLM part is optional** (`cicada-sandbox`). `DoorFile`'s `upstream`, `keyFile`, `budget` and `prices`
   are given all together or not at all (a partial set refuses to start, naming the missing field), and `betas` and
   `serverTools` only with them; `format` stays 1, so a door of this version still reads an older node's file. Without
   the LLM part the door serves `/ready` and its proxy, answers the LLM endpoints with 404, as any other path, reads no
   key, and writes `usage.json` with no request and cost 0. Not taken: an `llm` object in a `format` 2 file, which an
   older door image refuses for every run, Claude Code's too, until the host moves the image's tag.

2. **A `command` run with a profile gets a door** (`cicada-agents`). `egress.harness` goes away. A run has a door when
   it was set up with doors and is a `claudeCode` run with an LLM section, or a `command` run with an egress profile.
   A `command` run's door has the profile's hosts, a run token from `secret`, which reads no key secret, and no LLM
   part, so no budget. It takes the door's image, the egress network and the door's limits from the catalog's LLM
   section; a `command` spec with a profile and a policy answer without an LLM section is refused with `egress.door`.
   Not taken: a catalog section of its own for the door's settings, which changes every host's config for one rule.

3. **MCP tools stay with `claudeCode`.** `tool.harness` stays: no host asked for tools in a `command` run, and the
   program would need the door's MCP URL and token besides the proxy. The proposal's line on it is dropped.

4. **The end.** A `command` run with a door reads its usage like any run with one: its end has `egress` (tunnels and
   refused names) and `doorOutputs`, and no `llm`, as the door counted no request. `budgetExceeded` cannot happen.

5. **The version.** A run's saved setup and the door's request change (a door without LLM), so `AGENTS_VERSION` goes to
   5 and the agent contract snapshots are recorded again; a node of this version gives a `command` run a door that an
   older node's code would not replay.

## Tests

Door unit tests in `cicada-sandbox`: a file without the LLM part starts, proxies an allowed host, answers
`/v1/messages` with 404 and writes a zero usage; a partial set refuses to start. `TestActors` in
`crates/cicada-agents/tests/run.rs`: a `command` run with a profile starts its door with the hosts and no LLM part, its
end has `egress` and no `llm`; without an LLM section it is refused with `egress.door`; a `command` run without a profile
has no door, as today. E2E `AgentRunDockerTest`: a `command` run with a profile reaches the egress test's server through
the door with the proxy variables, and a host outside the profile is refused.

## Breakage

**BREAKING** through the agent contract snapshots (`AGENTS_VERSION` 5). A host that relied on `egress.harness` gets
`egress.door`, or a door. Handoff: the agents guide's egress section and its list of rules (`egress.harness` gone,
`egress.door` new), and a `command` run's door in "Running a run"; the upgrade note (snapshots, and the door image's
tag moving with the release).

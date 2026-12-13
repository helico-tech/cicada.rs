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
   it was set up with doors and is a `claudeCode` run with an LLM section, or a `command` run with an egress profile
   and an LLM section. The catalog answers its LLM section for a `command` spec with a profile too, resolved as for a
   `claudeCode` spec that names no model or budget (`catalog.rs`); the run keeps it and checks it as a Claude Code
   run's (`llm.invalid`), where today `Checked::llm` drops it for every `command` spec (round 1, B1). Only its door
   settings are used: the door's image, the egress network and the door's limits. A host's own policy must answer a
   section for such a spec; without one the spec is refused with `egress.door`, a rule the guide's table lists after
   `egress.invalid`. `DoorRequest` gains a field that says the door has no LLM part, absent and so false in a request
   an older node saved; with it `door_files` writes no LLM part and reads no key secret, and `secret` saves only the
   run token. A profile resolved for a `command` spec that lists the LLM upstream's host is still refused with
   `egress.invalid`, though its door has no upstream: one rule for every profile (round 2, note 4). A host without an
   API key writes an LLM section whose key secret it never fills: its `command` runs' doors read no key, and only a
   Claude Code run would end `notStarted` (`door`). Not taken: a catalog section of its own for the door's settings,
   which changes every host's config for one rule; a host on a subscription token (`door-subscription-token`) still has
   an LLM section.

3. **MCP tools stay with `claudeCode`.** `tool.harness` stays: no host asked for tools in a `command` run, and the
   program would need the door's MCP URL and token besides the proxy.

4. **The end.** A `command` run with a door reads its usage like any run with one (`with_door_counts`): its end has
   `egress` (tunnels and refused names), `doorOutputs`, and `llm` with no request and cost 0, which keeps the proxy's
   refusals by rule (`egressPlainHttp`, `egressToken`, `egressBusy`), counted only in `llm.refusals` (note 1).
   `budgetExceeded` cannot happen.

5. **The version.** A run's saved setup and the door's request change (a door without LLM), so `AGENTS_VERSION` goes to
   5 and the agent contract snapshots are recorded again; a node of this version gives a `command` run a door that an
   older node's code would not replay.

6. **The runner.** It already points every harness's program at the door's proxy, with the run token as the proxy's
   password (`proxy_env`), and gives `ANTHROPIC_BASE_URL` and `ANTHROPIC_API_KEY` only to Claude Code. The runner's
   scenario "A command run with a door" said the program gets nothing of the door's, true only while no `command` run
   had one; it now says it gets the proxy variables and not the LLM's, and the doc comment of
   `a_command_run_with_a_door_waits_and_gets_none_of_it` says so (round 2, B1).

## Tests

Door unit tests in `cicada-sandbox`: a file without the LLM part starts, proxies an allowed host, answers
`/v1/messages` with 404 and writes a zero usage; a partial set refuses to start. `TestActors` in
`crates/cicada-agents/tests/run.rs`: a `command` run with a profile starts its door with the hosts, no LLM part and no
key in its secret files, its end has `egress`, `doorOutputs` and an `llm` without requests; under a host policy without
an LLM section it is refused with `egress.door`, and with a bad one with `llm.invalid`; a `command` run without a
profile has no door and keeps dropping a section, as today; a `DoorRequest` saved by an older node reads as one with
the LLM part. E2E `AgentRunDockerTest`: a `command` run with a profile reaches the egress test's server through
the door with the proxy variables, and a host outside the profile is refused.

## Breakage

**BREAKING** through the agent contract snapshots (`AGENTS_VERSION` 5), and in `cicada-sandbox`'s API: `DoorFile`'s
`upstream`, `keyFile`, `budget` and `prices` become optional (note 2). A host that relied on `egress.harness` gets a
door, or `egress.door`. The rule table in `policy.rs`, which the contract snapshot holds, says
`claudeCode` spec in the rows of `llm.missing`, `llm.invalid` and `egress.invalid`: they name a `command` spec with a
profile too, and `egress.door` gets its row (note 3). Handoff: the agents guide's egress section, its list of run rules
(about line 145) and its table of rules (`egress.harness` gone,
`egress.door` after `egress.invalid`), its line "A `command` spec gets no section" (about line 187), and a `command`
run's door in "Running a run"; `docs/architecture.md`'s `cicada-sandbox` and `cicada-agents` rows (Claude Code only,
"4 since 0.38.0"); the upgrade note: snapshots recorded again, and a node's catalog that still names an older door
image makes a `command` run with a profile fail `door` only after the runner's 5-minute wait for the door (note 4).

## Design review

Round 1 (`sandbox-door-command.design.1`, not yet): B1 a `command` run had no LLM section to take the door's settings
from: the catalog answers it for a spec with a profile, the run keeps and checks it, and `DoorRequest` marks a door
without the LLM part; B2 the spec deltas now modify every requirement that said a `command` run has no door, the
door's start and usage, and the version. Notes taken: the end keeps `llm` for the proxy's refusals, the
`cicada-sandbox` break, the handoff's places, the old door image in the upgrade note, the rule's place in the table.
The question whether Factory's catalog has an LLM section: it will, as its runs are Claude Code runs too, on a key or,
with `door-subscription-token`, a subscription's token. Round 2 checks the rewritten decision 2.

Round 2 (`sandbox-door-command.design.2`, not yet): round 1 settled; B1 the runner's scenario of a `command` run with
a door now gives it the proxy variables (decision 6). Notes taken: the run file names the door for both harnesses, the
catalog's scenario for a `command` spec, the rule table's rows, the LLM upstream's host still refused. Its question,
a host without an API key, is answered in decision 2. No third round: each fix is the reviewer's own.

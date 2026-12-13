# Docs handoff for sandbox-door-llm

Version: 0.37.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A Claude Code run now talks to the LLM through its door, with the run token as its key, and never holds the real key.
The run file names the door; the runner in the agent's container waits for the door to be ready before it starts the
program, whatever the harness, and starts Claude Code against it.

Public items:

- `cicada-sandbox`: `RunFile.door: Option<DoorAccess>` (`format` stays 1; written only when set) and
  `RunFile::door(url, token)`; `DoorAccess` (`#[non_exhaustive]`: `url`, `token`) with `DoorAccess::new` and
  `DoorAccess::authority`, which gives `<host>:<port>` of a URL that is exactly `http://<host>:<port>`;
  `RunContext.env_remove` (a `BTreeSet<String>`) and the builder `RunContext::env_remove(name)`, the variables a
  harness takes out of the program's environment. The rustdoc of `Outcome::RunnerFailed` names the door's time-out.
- `cicada-agents`: `ContainerRequest.door_token: Option<String>` (`doorToken`, written only when set). The agent
  container's contract changes at the same version (`AGENTS_VERSION` 3, already raised in 0.37.0).

Behaviour:

- The agent's `/in/run.json` of a Claude Code run with a door holds `"door": {"url": "http://door:8080", "token":
  "<run token>"}`, the token the run's `secret` step saved, the same on every replay.
- With a door, after every `badInput` check, the runner asks `GET /ready` every 500 ms over plain HTTP/1.1, each try
  at most 2 seconds with the host looked up again, until it answers `204`. Past 5 minutes the runner ends
  `runnerFailed` (exit 6) with "the door did not answer GET /ready within 5 minutes" on stderr and in `end.json`'s
  `message`. The run's end then depends on the door. A door that stopped on its own (`exited`, `failed` or `timedOut`)
  makes the run `failed` (`door`), with the door's code, kind, message and log tail (`RunEnd::with_door`,
  `crates/cicada-agents/src/end.rs`). A door still starting, or running but unreachable, when the wait times out makes
  it `failed` (`runnerFailed`), with the runner's message and no door log tail; the run stops the door and removes its
  container with the agent's. A SIGTERM while the runner waits ends the run `stopped`; the program never starts. A
  door URL other than `http://<host>:<port>` (an `https` one, a path, a missing port) is `badInput`.
- Claude Code gets `ANTHROPIC_BASE_URL` set to the door's URL and `ANTHROPIC_API_KEY` set to the run token, over any
  the image or the runner's environment sets, and no `ANTHROPIC_AUTH_TOKEN` or `CLAUDE_CODE_OAUTH_TOKEN`. A `command`
  program with a door waits for it too, and gets none of this in its environment.
- A container request saved without `doorToken` (a run without a door, or saved before this change) writes no door,
  and Claude Code starts as before.

Proven by: the unit tests of the wait in `crates/cicada-sandbox/src/ready.rs`, and of `prepare`'s time-out,
`a_door_that_never_answers_fails_the_runner_at_the_limit` in `crates/cicada-sandbox/src/runner.rs`; in
`crates/cicada-sandbox/tests/runner.rs` `claude_code_starts_once_the_door_is_ready_with_the_door_as_its_only_key`,
`a_command_run_with_a_door_waits_and_gets_none_of_it`, `without_a_door_claude_code_keeps_the_runners_environment`,
`a_stop_while_waiting_for_the_door_ends_stopped` and `a_bad_door_url_is_bad_input`; the doctests of `DoorAccess` and
`RunContext`; in `crates/cicada-agents/tests/run.rs` `the_agents_run_file_names_the_door_and_the_token_not_the_key`,
`a_run_replayed_after_its_secret_step_keeps_its_token`, `a_request_saved_without_a_door_token_writes_no_door` and the
contract snapshot `tests/contracts/test.agent-container.json`; and the E2E step
`a_claude_code_runs_door_answers_on_its_run_network_only` of `AgentRunDockerTest`, whose fake `claude` (its image sets
`ANTHROPIC_API_KEY=image-key`) sees the run token, gets `404` from the door on `GET /v1/models` with it and `401` with
another, and holds no part of the test's key in the container's environment, its own or `/in/run.json`. No guarantee
row changes; no doctest, link or skill route breaks.

## 1. Claude Code runs reach a model now, for the agents guide's introduction

**Where.** `docs/guide/agents.md`, the paragraph after the list of parts (lines 14-16 now), which starts
`**Command runs work end to end. Claude Code runs cannot reach a model yet**`.
**Text.** "**Command runs and Claude Code runs work end to end.** A Claude Code run reaches its model through its
door, a container of its own beside the agent that holds the real key; the agent gets only a run token that opens this
run's door. Still to come: the run's usage and cost in its end (`sandbox-door-usage`), and Claude Code's server tools
and other egress, such as web search and fetch (`sandbox-door-egress`, `sandbox-egress-*`)." Keep the pointer to
ADR 0097.
**Caveats.** No run against the real API has been recorded yet: the E2E proves the token and the door's refusals
with a fake `claude`, not a model's answer. Say so plainly, or wait with "work end to end" until the change loop's
recorded run (R1) lands; the owner decides.

## 2. Claude Code talks to the LLM through its door, for the agents guide

**Where.** `docs/guide/agents.md`, `Claude Code in the run` (a new paragraph after the first), and `The folders`
(the `run.json` fields).
**Text.**

- `The folders`: `run.json` also has an optional `"door": {"url", "token"}`: the run's door on its network,
  `http://door:8080`, and the run token. The node writes it for a Claude Code run that has a door.
- `Claude Code in the run`: "A Claude Code run reaches the LLM only through its door. Before the program starts, the
  runner waits for the door's `GET /ready` to answer `204`, asking every half second for at most 5 minutes. It then
  starts Claude Code with `ANTHROPIC_BASE_URL` set to the door and `ANTHROPIC_API_KEY` set to the run token, and
  removes `ANTHROPIC_AUTH_TOKEN` and `CLAUDE_CODE_OAUTH_TOKEN`, so a key in the image is never used. The door swaps in
  the real key; the agent never holds it. The token opens only this run's door." A `command` run with a door waits for
  it too, without the door in its environment.
- `Outcomes and exit codes`, the row of `runnerFailed`: "… or the run's door did not answer `GET /ready` within 5
  minutes; the cause is on stderr"; the row of `badInput`: "… or the door's URL is not `http://<host>:<port>`".

**Caveats.** An image's `ANTHROPIC_API_KEY` is replaced, not kept: an operator cannot give the agent a key of their
own. The wait counts against the run's time limit.

## 3. The door's wait, for the operations guide

**Where.** `docs/operations.md`, where agent runs and their doors are run (with the egress network and the secret
store of `sandbox-door-container`'s handoff).
**Text.** A Claude Code run's agent waits at most 5 minutes for its door to answer `GET /ready`, room for the pull of
the door's image on a new node. A door that does not come up in time ends the run in one of two ways:

- The door stopped on its own (it exited, failed or timed out): the run ends `failed` with the reason `door`, and its
  end holds the door's exit code, failure kind, message and log tail. Start from that log tail: a bad key file, a
  config the door refused, an upstream it cannot reach.
- The door was still starting, or running but unreachable, when the wait ran out: the run ends `failed` with the
  reason `runnerFailed` and the message "the door did not answer GET /ready within 5 minutes", and no door log tail;
  the door's container (`agent-door-<id>`) is stopped and removed with the run, so look before it goes, or at the
  node's log, the image's pull and the run's network.

Pre-pull the door's image on new nodes to keep the wait short.

## 4. Rebuild the agent images, for the upgrade guide

**Where.** `docs/how-to/upgrading.md`, `Upgrade to 0.37.0` (with the other notes of this batch).
**Text.** Rebuild the agent images (`images/agent/Dockerfile`, the `claude-code` target and any image built on it,
with the `cicada-sandbox` of 0.37.0). The runner of an older image does not know the run file's `door` and ends every
Claude Code run with a door `badInput` ("run.json does not match format 1: unknown field `door`"). A host's own
`ContainerRequest` snapshots are recorded again with `CICADA_UPDATE_CONTRACTS=true` (the container's contract gains
`doorToken`).

## 5. The architecture rows

**Where.** `docs/architecture.md`, the rows `cicada-sandbox` and `cicada-agents`.
**Text.** `cicada-sandbox`: "… `/in/run.json` may name the run's door (`url`, `token`): the runner then waits for its
`GET /ready` (at most 5 minutes, else `runnerFailed`) and starts Claude Code with the door as `ANTHROPIC_BASE_URL` and
the run token as `ANTHROPIC_API_KEY`, no other key variable"; the closing "No door or transcript store yet" becomes
"No transcript store yet". `cicada-agents`: the
agent's run file of a Claude Code run names its door, `http://door:8080`, with the run token its `secret` step saved
(`ContainerRequest.door_token`); the agent never holds the real key.

## Blocking

None.

## Status

Base: `main` at `b92653c7` (Ready sandbox-door-egress). Build round: `cargo fmt --all --check`, `cargo clippy
--workspace --all-targets -- -D warnings`, `cargo test --workspace`, `bash scripts/ci/feature-builds.sh`, `openspec
validate sandbox-door-llm --strict`, and the E2E class `AgentRunDockerTest` on this Mac's Docker (8 passed). After code
review 1 and the rebase: `cargo fmt --all --check`, `cargo clippy -p cicada-sandbox -p cicada-agents --all-targets
--all-features -- -D warnings`, `cargo test -p cicada-sandbox --all-features`, `cargo test -p cicada-examples --test
docs` and `openspec validate sandbox-door-llm --strict`.
All prose above is proposed text; none of it is written yet.

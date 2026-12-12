# Design

The fourth piece of the door line (ADR 0097, part 7): the agent reaches the LLM only through its run's door, with the
run token as its key, and never holds the real key. `sandbox-door-container` starts the door; this change tells the
runner where it is and starts Claude Code against it. Version: the unreleased 0.37.0.

## Decisions

1. **The run file names the door.** `RunFile.door: Option<DoorAccess>` (`serde(default)`, so `format` stays 1):
   `url` and `token`. The URL is `http://<host>:<port>` with no path; any other is `badInput`. Not taken: the token
   as a secret file, as the agent holds it anyway and it opens only this run's door.

2. **The agent's request carries it.** `AgentContainer`'s request gains `door: Option<DoorAccess>` (`serde(default)`);
   the run's `start` step fills it, when the run has a door, with `http://door:8080` and the token the `secret` step
   journaled, so every replay sends the same; `inputs` writes it into `/in/run.json`. A request without it, saved
   before the upgrade or of a run without a door, starts Claude Code as before. The agent's container gets no key in
   its environment, files or request; the contract snapshot is regenerated (`AGENTS_VERSION` already rose in 0.37.0).

3. **The runner waits for the door.** With a door, before it starts the program, the runner asks `GET /ready` over a
   plain HTTP/1.1 connection (no client library: a `TcpStream`, one request, the status line read) every 500 ms, for
   at most 5 minutes, room for the door's image pull on a new node; a `204` goes on. The time-out ends the run
   `runnerFailed` (exit 6) with "the door did not answer GET /ready within 5 minutes" on stderr: the runner could not
   reach its own part of the run, and no new outcome changes `end.json`. A stop while it waits ends `stopped`, as now.
   Not taken: a new outcome (a wire change for one cause); a wait without a limit (a run held until its time limit).

4. **Claude Code's environment.** With a door the runner sets `ANTHROPIC_BASE_URL` to the door's URL and
   `ANTHROPIC_AUTH_TOKEN` to the token (the door takes it as `Authorization: Bearer`, the way Claude Code talks to an
   LLM gateway), and removes `ANTHROPIC_API_KEY` and `CLAUDE_CODE_OAUTH_TOKEN` from the program's environment, so a
   key baked into an operator's image is never used: `RunContext` gains `env_remove`, which `run_program` applies.
   Non-essential traffic is already off (`sandbox-runner`). A `command` run gets none of this, door or not.

## Tests

`cicada-sandbox` (`tests/runner.rs`, with a fake door in the test): a run file with `door` waits for `/ready` (the
fake answers 503 twice, then 204) and starts the program with `ANTHROPIC_BASE_URL` and `ANTHROPIC_AUTH_TOKEN`, without
`ANTHROPIC_API_KEY` and `CLAUDE_CODE_OAUTH_TOKEN` though the runner's own environment has them; a door that never
answers ends `runnerFailed` after the time-out (a test constant, the 5 minutes in the binary); a stop while waiting
ends `stopped`; a URL with a path or `https` is `badInput`; a run file without `door` starts as before. `cicada-agents`
on the fake runtime: a `claudeCode` run's `/in/run.json` names `http://door:8080` and the token the `secret` step
journaled, also after a replay; a request saved without `door` writes none. E2E (`AgentRunDockerTest`): the fake
`claude` of `sandbox-door-container` also reads `ANTHROPIC_BASE_URL` and `ANTHROPIC_AUTH_TOKEN` and asks the door
`GET /v1/models` with the token (the door answers `404`: the token passed, the path is refused) and with another
token (`401`), and writes the statuses and whether `ANTHROPIC_API_KEY` is set to `/out`; the test finds `404`, `401`
and no key, and that the agent container's environment and `/in/run.json` hold no part of the test's key.

## Out of scope

A fake upstream behind the door in Docker (the door's own tests forward to one; a `caFile` for a private gateway is a
later change if wanted); the usage in the run's end (`sandbox-door-usage`); server tools (`sandbox-door-egress`). The
recorded run against the real API (the proposal's finding) is made by the change loop after this lands, with the
owner's yes (R1, 2026-12-12), and its findings go to `sandbox-door-usage`'s catalog lists.

## Breakage

- New public items: `RunFile.door`, `DoorAccess`, `RunContext::env_remove`. Nothing breaks: the fields are optional
  and `RunContext` is `#[non_exhaustive]`.
- Handoff: the agents guide, "a Claude Code run talks to the LLM through its door" (the run file's `door`, the wait,
  the environment); the operations guide, the 5-minute wait and the `runnerFailed` it gives.

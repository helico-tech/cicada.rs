# Design

The fourth piece of the door line (ADR 0097, part 7): the agent reaches the LLM only through its run's door, with the
run token as its key, and never holds the real key. `sandbox-door-container` starts the door; this change tells the
runner where it is and starts Claude Code against it. Version: the unreleased 0.37.0.

## Decisions

1. **The run file names the door.** `RunFile.door: Option<DoorAccess>` (`serde(default)`, so `format` stays 1):
   `url` and `token`. The URL is `http://<host>:<port>` with no path; any other is `badInput`. Not taken: the token
   as a secret file, as the agent holds it anyway and it opens only this run's door.

2. **The agent's request carries the token.** `AgentContainer`'s request gains `doorToken: Option<String>`
   (`serde(default)`), as `DoorAccess` has no schema and the request derives one (round 1, B1); the run's `start` step
   fills it, when the run has a door, with the token the `secret` step journaled, so every replay sends the same;
   `inputs` builds `DoorAccess` with `http://door:8080` and that token and writes it into `/in/run.json`. A request
   without it, saved before the upgrade or of a run without a door, starts Claude Code as before. The agent's container
   gets no key in its environment, files or request; the contract snapshot is regenerated (`AGENTS_VERSION` already rose
   in 0.37.0).

3. **The runner waits for the door.** With a door, after every `badInput` check and before it starts the program,
   whatever the harness, the runner asks `GET /ready` over a plain HTTP/1.1 connection (no client library: the host
   looked up again on each try, a `TcpStream`, one request, the status line read, each try bounded by 2 seconds) every
   500 ms, for at most 5 minutes, room for the door's image pull on a new node; a `204` goes on. The wait takes its
   limit as an argument, so its unit tests use a short one and the binary has no setting for it (round 1, note 1). The
   time-out ends the run `runnerFailed` (exit 6) with "the door did not answer GET /ready within 5 minutes" on stderr,
   and the run then ends `failed` (`runnerFailed`): the runner could not reach its own part of the run, and no new
   outcome changes `end.json` (round 1, Q1, decided in the loop: kept); the rustdoc of `Outcome::RunnerFailed` names
   this cause. A stop while it waits ends `stopped`, as now. Not taken: a new outcome (a wire change for one cause); a
   wait without a limit (a run held until its time limit).

4. **Claude Code's environment.** With a door the runner sets `ANTHROPIC_BASE_URL` to the door's URL and
   `ANTHROPIC_API_KEY` to the token, which Claude Code sends as `x-api-key`, as `sandbox-door`'s recording saw and
   the door takes, and removes `ANTHROPIC_AUTH_TOKEN` and `CLAUDE_CODE_OAUTH_TOKEN` from the program's environment, so
   a key baked into an operator's image is never used: `RunContext` gains `env_remove`, which `run_program` applies.
   Not taken: `ANTHROPIC_AUTH_TOKEN` (`Authorization: Bearer`), which the door also takes but no run has tried with
   the pinned Claude Code (round 1, "not checked"). Non-essential traffic is already off (`sandbox-runner`). A
   `command` run with a door waits for it and gets no environment of it (round 1, note 2).

## Tests

`cicada-sandbox` (`tests/runner.rs`, with a fake door in the test): a run file with `door` waits for `/ready` (the fake
answers 503 twice, then 204) and starts the program with `ANTHROPIC_BASE_URL` and `ANTHROPIC_API_KEY` set to the token,
without `ANTHROPIC_AUTH_TOKEN` and `CLAUDE_CODE_OAUTH_TOKEN` though the runner's own environment has them, and
`ANTHROPIC_API_KEY` replaced; a `command` run with a door waits and gets none of it; a stop while waiting ends
`stopped`; the wait's unit tests: a door that never answers gives the time-out after a short limit, a try that hangs is
cut at 2 seconds; a URL with a path or `https` is `badInput`; a run file without `door` starts as before.
`cicada-agents` on the fake runtime: a `claudeCode` run's `/in/run.json` names `http://door:8080` and the token the
`secret` step journaled, also after a replay; a request saved without `doorToken` writes no door. E2E
(`AgentRunDockerTest`): the fake image of `sandbox-door-container` sets `ANTHROPIC_API_KEY=image-key` in its Dockerfile
(round 1, note 4); its `claude` reads `ANTHROPIC_BASE_URL` and `ANTHROPIC_API_KEY` and asks the door `GET /v1/models`
with that key (the door answers `404`: the token passed, the path is refused) and with another (`401`), and writes the
statuses and the key it saw to `/out`; the test finds `404`, `401` and the run's token, not `image-key`, and that the
agent container's environment and `/in/run.json` hold no part of the test's key.

## Out of scope

A fake upstream behind the door in Docker (the door's own tests forward to one; a `caFile` for a private gateway is a
later change if wanted); the usage in the run's end (`sandbox-door-usage`); server tools (`sandbox-door-egress`). The
recorded run against the real API (the proposal's finding) is made by the change loop after this lands, with the
owner's yes (R1, 2026-12-12), and its findings go to `sandbox-door-usage`'s catalog lists.

## Breakage

- New public items: `RunFile.door`, `DoorAccess`, `RunContext::env_remove`; the request's `doorToken`. The fields
  are optional and `RunContext` is `#[non_exhaustive]`. An agent image built before 0.37.0 does not know the run
  file's `door` and ends every Claude Code run with a door `badInput`: images are rebuilt at 0.37.0 (the upgrade
  guide; round 1, note 3).
- Handoff: the agents guide, "a Claude Code run talks to the LLM through its door" (the run file's `door`, the wait,
  the environment); the operations guide, the 5-minute wait and the `failed` (`runnerFailed`) it gives; the upgrade
  guide's image rebuild; the `cicada-sandbox` and `cicada-agents` rows of `docs/architecture.md`.

## Design review

Round 1 (`sandbox-door-llm.design.1`, not yet): B1 the request holds `doorToken`, `inputs` builds `DoorAccess`. Notes
taken: the wait unit-tested with a short limit, each try bounded, the host looked up on each try, the wait after the
`badInput` checks; a `command` run with a door waits, without the environment; old images, `RunnerFailed`'s rustdoc,
the architecture rows; the E2E's image key; `NO_PROXY` for the door in `sandbox-door-egress`'s proposal. Q1 decided in
the loop: `runnerFailed` kept. `ANTHROPIC_API_KEY` instead of `ANTHROPIC_AUTH_TOKEN`, the path the recording proved. No
round 2: each fix is a line.

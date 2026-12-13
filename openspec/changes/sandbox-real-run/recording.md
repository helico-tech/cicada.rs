# Claude Code through the door against the real Anthropic API

Recorded on 2026-12-13 for design decisions 1 to 7. Claude Code 2.1.346 in the agent image (`images/agent/Dockerfile`,
target `claude-code`), the suite's `door` image, on this Mac's Docker (OrbStack, engine 29.4.0), with `upstream`
`https://api.anthropic.com` and the owner's key K1. **No request reached the API**: the door refused the first
request of every run with its `message` rule (finding 1), so nothing was spent and none of the comparisons of
decisions 5 and 6 could be made. The step is kept for the run again once the door lets Claude Code through.

## Method

- The step, `recording-step.rs` in this folder (decision 1): the class `RealRunRecording`, put into the worktree's E2E
  suite only while it ran, from `AgentRunDockerTest`'s door setup: a node on a SQLite file hosting `AgentRuns` with
  `DockerRuntime`, a `FolderOutputStore`, the egress network `cicada-rs-e2e-egress`, the real `claude-code` image, a
  time limit of `PT5M`, and the ten betas of `llm.rs`'s example. One step per run, run alone with
  `CICADA_E2E=1 CICADA_E2E_ONLY=RealRunRecording::real_run_<x> cargo test -p cicada-e2e -- --nocapture`. A step waits
  for its run's end past the suite's 4-minute bound of a test (it blocks its worker with `block_in_place`), so the bound
  cannot cut a run before `PT5M`.
- The key (decision 2): `FolderSecrets` on `~/.config/cicada`, `keySecret` `anthropic.key`; the step never reads it.
- What a run left (the node's SQLite file, the output store with the agent's and the door's `/out` and their container
  logs, the door's log, the end) stayed in the builder's scratch folder, outside the repository.
- The task of runs a to c: a checkout of a one-commit repository whose `numbers.txt` holds four numbers; read it and
  report its lines and sum through `submit_result`, with an output schema. Run d: one WebSearch for the year of Rust
  1.0, with a year and a URL as the result, no mount (a mount is `private`, the search `untrusted` and `exit`).
- Task 1's check: a `command` run through the step on the same checkout completed with `{"lines": 4, "sum": 50}`.

## Prices (decision 4)

From Anthropic's pricing page (`platform.claude.com/docs/en/about-claude/pricing`), fetched 2026-12-13, USD per million
tokens; the models page gives both models a 1M-token context:

| Model | Input | 5m cache write | 1h cache write | Cache read | Output |
| --- | --- | --- | --- | --- | --- |
| `claude-opus-5-5` | 4 | 5 | 8 | 0.20 | 20 |
| `claude-haiku-5-5`, prompts up to 100,000 tokens | 0.10 | 0.125 | 0.20 | 0.01 | 0.50 |
| `claude-haiku-5-5`, prompts over 100,000 tokens | 0.50 | 0.625 | 1 | 0.05 | 2.50 |

Web search: $10 per 1,000 searches (`serverToolRequest` 0.01). Opus 5.5's cache read is 0.05× its input, not 0.1×.
These match the API reference cached 2026-11-03 that the design names. The step gives Haiku the tier up to 100K.

## The runs

Each ran alone; after each the door's `usage.json` was read before the next (decision 3's stop rule was never near).

| Run | Model | Budget | Expected | Run end | Runner end | Door: requests, refusals, cost |
| --- | --- | --- | --- | --- | --- | --- |
| a | `claude-haiku-5-5` | $0.10 | `completed` | `failed` after 2 s | `programFailed`, exit 1 | none, `message` 1, $0 |
| b | default, `claude-opus-5-5` | $0.40 | `completed` | `failed` after 2 s | `programFailed`, exit 1 | none, `message` 1, $0 |
| c | `claude-haiku-5-5` | $0.001 | `budgetExceeded` | `failed` after 2 s | `programFailed`, exit 1 | none, `message` 1, $0 |
| d | `claude-haiku-5-5`, `web_search` | $0.10 | `completed`, one search | `failed` after 2 s | `programFailed`, exit 1 | none, `message` 1, $0 |

- The door's log of each: Claude Code's MCP session with the door (`server/discover`, `initialize`,
  `notifications/initialized` and `tools/list` 2xx; `GET /mcp` 405, the stream the door does not offer, which Claude
  Code goes on without), then `POST /v1/messages <model> 403`. Claude Code's message in the transcript: `API Error: 403 the door refuses: the
  message key "output_config" is not allowed`; it took the 403 as `authentication_failed` and exited 1.
- The session copy (`<out>/session/`): one synthetic assistant answer with no usage; its `cost-state` has
  `totalCostUSD` 0. Claude Code's own cost (the transcript's `usage` event, `costUsd`) is 0.0 in each run.
- **Total by the door's count: $0** (every `requests` empty: nothing went upstream). The Console's cost of the day
  should show nothing from these runs.

## What could not be checked

All of decisions 5 and 6 wait for a run that reaches the API: that answers stream through unchanged; the door's
counted cost against the session copy's usage, Claude Code's `total_cost_usd` and the published prices; whether a
request's prompt passes 100K tokens on Haiku; run c's `budgetExceeded`; run d's search, `pause_turn` (not seen, as no
answer came) and the server tool's blocks sent back; whether a header the door drops matters.

## Findings

1. **New, blocking: the door refuses every request of the real Claude Code.** With `per-turn-control-2026-07-01`,
   Claude Code 2.1.346 sends a message of role `system` that carries `output_config` (`{"effort": "medium"}`) beside
   `role` and `content`; the door's `MESSAGE_KEYS` (`crates/cicada-sandbox/src/door/rules.rs`) allows only `role` and
   `content`, so the first request of any model is refused 403 (`message`). Seen in the session copy's request record
   (the request's messages, which Claude Code keeps; the raw record is not kept here). The first recording
   (`sandbox-door/recording.md`) lists the messages' roles but no message key besides those two, so its fake runs
   either did not get the key or it was missed. Needs a door change (allow a message's `output_config` and check its
   keys, as the top level's is), then this step again.
2. **Owner `sandbox-door-catalog`'s note, now confirmed (decision 4, note 5): the Opus 5.5 prices in code are Opus
   5's.** `llm.rs`'s rustdoc example and the E2E's `llm_section` price `claude-opus-5-5` at $5, $25, $6.25, $10 and
   $0.50; the page says $4, $20, $5, $8 and $0.20. A later code change; the agents guide's example is the docs
   session's.
3. **New: the catalog's rule of the highest tier over-counts Haiku 5.5 five times.** `LlmConfig`'s rustdoc says to
   give each model its highest tier; Haiku 5.5's is $0.50 and $2.50, five times the bill of every prompt up to
   100,000 tokens, and the door's `Price` has no step. The same rustdoc's example prices Haiku at the lower tier,
   against its own rule. Needs a price with a step, or a decision to keep the rule and say what it costs.
4. **New, a note: a run's session copy holds its requests.** `<out>/session/*.jsonl` of Claude Code 2.1.346 has
   `api-request-blob` records (each request's messages, its `system`-role messages included), `api-request` records
   with the request's parameters, and a `cost-state` record with `totalCostUSD` and `modelUsage` per model. So a run's
   outputs hold what Claude Code sent, and decision 5's comparison can take Claude Code's own per-model totals from
   there besides the answers' `usage`.
5. **New, a note for a kept step:** the suite's 4-minute bound of a test (`TEST_TIMEOUT`) is shorter than a run's
   `PT5M`; the step blocks its worker to wait past it. A kept E2E step after each Claude Code bump (decision 1, not
   taken) would need a bound of its own.

No key, raw system prompt, raw request or raw transcript is in this folder. `grep -rlF -f ~/.config/cicada/anthropic.key`
over the scratch folder of the runs (outputs, SQLite files, door logs, ends, suite logs), the suite's `e2e-logs` and
this folder exited 1.

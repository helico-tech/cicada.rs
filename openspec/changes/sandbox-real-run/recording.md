# Claude Code through the door against the real Anthropic API

Recorded on 2026-12-13 for design decisions 1 to 7. Claude Code 2.1.346 in the agent image (`images/agent/Dockerfile`,
target `claude-code`) and the suite's `door` image, built from `main` at 0.38.1, on this Mac's Docker (OrbStack,
engine 29.4.0), with `upstream` `https://api.anthropic.com` and the owner's key K1. All four runs reached the API and
ended as expected. The door's count equals Claude Code's own cost and the published prices to the nano-dollar on
every run. **Total spent by the door's count: $0.122444300.**

## Method

- The step, `recording-step.rs` in this folder (decision 1): the class `RealRunRecording`, put into the worktree's E2E
  suite only while it ran, from `AgentRunDockerTest`'s door setup: a node on a SQLite file hosting `AgentRuns` with
  `DockerRuntime`, a `FolderOutputStore`, the egress network `cicada-rs-e2e-egress`, the real `claude-code` image, a
  time limit of `PT5M`, and the ten betas of `llm.rs`'s example. One step per run, run alone with
  `CICADA_E2E=1 CICADA_E2E_ONLY=RealRunRecording::real_run_<x> cargo test -p cicada-e2e -- --nocapture`. A step waits
  for its run's end past the suite's 4-minute bound of a test (it blocks its worker with `block_in_place`), so the bound
  cannot cut a run before `PT5M`. The filter is a substring, so `real_run_c` runs `real_run_command` first, which makes
  no API call.
- The key (decision 2): `FolderSecrets` on `~/.config/cicada`, `keySecret` `anthropic.key`; the step never reads it.
- What a run left (the node's SQLite file, the output store with the agent's and the door's `/out` and their container
  logs, the door's log, the end) stayed in the builder's scratch folder, outside the repository.
- The task of runs a to c: a checkout of a one-commit repository whose `numbers.txt` holds four numbers; read it and
  report its lines and sum through `submit_result`, with an output schema. Run d: one WebSearch for the year of Rust
  1.0, with a year and a URL as the result, no mount (a mount is `private`, the search `untrusted` and `exit`).
- Task 1's check: a `command` run through the step on the same checkout completed with `{"lines": 4, "sum": 50}`.
- What is compared (decision 5): the door's `usage.json` and its log line per request; the session copy
  (`<out>/session/`), each answer's `usage` counted once by message id, and its `cost-state` record; Claude Code's own
  cost, the transcript's `usage` event (`costUsd`, from `total_cost_usd`); and the tokens priced at the published
  prices.

## Prices (decision 4)

From Anthropic's pricing page (`platform.claude.com/docs/en/about-claude/pricing`), fetched 2026-12-13, USD per million
tokens; the models page gives both models a 1M-token context:

| Model | Input | 5m cache write | 1h cache write | Cache read | Output |
| --- | --- | --- | --- | --- | --- |
| `claude-opus-5-5` | 4 | 5 | 8 | 0.20 | 20 |
| `claude-haiku-5-5`, prompts up to 100,000 tokens | 0.10 | 0.125 | 0.20 | 0.01 | 0.50 |
| `claude-haiku-5-5`, prompts over 100,000 tokens | 0.50 | 0.625 | 1 | 0.05 | 2.50 |

Web search: $10 per 1,000 searches (`serverToolRequest` 0.01). Opus 5.5's cache read is 0.05× its input, not 0.1×.
These match the API reference cached 2026-11-03 that the design names. The step gives Haiku the tier up to 100K; no
request of any run passed 100K tokens (the largest prompt, input plus cache writes and reads, was 19,941 tokens).

## The runs (second attempt, 2026-12-13, after `door-system-output-config`)

Each ran alone; after each the door's `usage.json` was read before the next. No run passed its budget by more than
$0.05 and the total stayed far below $0.80.

| Run | Model | Budget | Run end | Result | Door: requests, refusals | Door's cost |
| --- | --- | --- | --- | --- | --- | --- |
| a | `claude-haiku-5-5` | $0.10 | `completed` after 8 s | `{"lines": 4, "sum": 50}` | 5, none | $0.003630235 |
| b | default, `claude-opus-5-5` | $0.40 | `completed` after 7 s | `{"lines": 4, "sum": 50}` | 3, none | $0.104274200 |
| c | `claude-haiku-5-5` | $0.001 | `budgetExceeded` after 2 s | none | 1, `budget` 1 | $0.001020315 |
| d | `claude-haiku-5-5`, `web_search` | $0.10 | `completed` after 8 s | `{"year": 2015, "url": "https://en.wikipedia.org/wiki/Rust-lang"}` | 5, none | $0.013519550 |

Tokens the door counted, against the session copy:

| Run | Input | Output | 5m cache writes | 1h cache writes | Cache reads | Searches |
| --- | --- | --- | --- | --- | --- | --- |
| a | 10 | 851 | 19,583 | 0 | 75,586 | 0 |
| b | 8 | 284 | 18,276 | 0 | 35,911 | 0 |
| c | 2 | 56 | 7,025 | 0 | 11,399 | 0 |
| d | 13,693 | 796 | 8,540 | 0 | 68,475 | 1 |

- **a, b, c:** the answers' `usage` in the session copy sums to the door's counts exactly; priced at the published
  prices, it gives the door's cost to the nano-dollar; Claude Code's `costUsd` is the same (b's is
  `0.10427419999999998`, a float of $0.1042742). Claude Code wrote only 5-minute cache writes.
- **c:** the first request passed and cost $0.001020315, $0.000020315 over the budget; the next was refused 403
  (`budget`) before it went out. Claude Code exited 1 (runner `programFailed`), and the run's end is `budgetExceeded`,
  as `RunEnd::with_usage` replaces `failed`. Its first request read 11,399 tokens from the cache that run a wrote: the
  prompt cache is shared across runs on the same key.
- **d:** Claude Code's WebSearch was its own side request (the third of the five in the door's log): 13,685
  input and 353 output tokens, no cache, one search, $0.011545. The main session's answers do not hold it; the session
  copy's `cost-state` does: its `modelUsage` for `claude-haiku-5-5` (13,693 input, 796 output, 8,540 cache writes,
  68,475 reads, one `webSearchRequests`, `costUSD` 0.01351955) equals the door's counts and cost. The door counted
  the search once at `serverToolRequest`, which is the published $0.01. The runner's `end.json` and the transcript's
  `usage` event give the main loop's tokens only (8 input, 443 output) next to the whole cost (finding 3).
- **`pause_turn`:** not seen. The search's side request was one request with one search, and Claude Code turned its
  answer into WebSearch's client `tool_result`; no `server_tool_use` or `web_search_tool_result` block came back in a
  main turn. One search says nothing of more (design, note 2).
- **Streaming and headers:** every transcript parses (no line unread) and every run ended as expected, so the answers
  came through the door unchanged in what Claude Code reads, and no header the door drops mattered.

## The first attempt (2026-12-13, before `door-system-output-config`)

Every run's first request was refused 403 by the door's `message` rule: Claude Code 2.1.346, with
`per-turn-control-2026-07-01`, sends a message of role `system` that carries `output_config` (`{"effort": "medium"}`),
and the door allowed only `role` and `content` on a message. Each run ended `failed` (runner `programFailed`, exit 1)
after 2 s, with no request upstream and $0 spent; Claude Code took the 403 as `authentication_failed`. Fixed on `main`
by `door-system-output-config` (0.38.1), which lets a `system` message's `output_config` through with only a string
`effort`, or empty; the second attempt above ran on it.

## Findings

1. **Owner: the design's decision 4 (note 5), now confirmed: the Opus 5.5 prices in code are Opus 5's.** `llm.rs`'s
   rustdoc example and the E2E's `llm_section` price `claude-opus-5-5` at $5, $25, $6.25, $10 and $0.50; the page
   says $4, $20, $5, $8 and $0.20. A later code change; the agents guide's example is the docs session's (handoff).
2. **New: the catalog's rule of the highest tier over-counts Haiku 5.5 five times.** `LlmConfig`'s rustdoc says to
   give each model its highest tier; Haiku 5.5's is $0.50 and $2.50, five times the bill of every prompt up to
   100,000 tokens, which every request here was, and the door's `Price` has no step. The same rustdoc's example
   prices Haiku at the lower tier, against its own rule. These runs priced Haiku at the lower tier and matched the
   bill; at the highest tier the door would have counted runs a, c and d five times over (the search's $0.01 aside).
   Needs a price with a step, or a decision to keep the rule and say what it costs.
3. **New: the runner's usage leaves out Claude Code's side requests.** The `usage` of `end.json` and of the
   transcript's `usage` event comes from Claude Code's `result`, whose tokens are the main loop's only, while its
   `costUsd` is the whole run's: run d's says 443 output tokens and $0.01351955, the door 796 and the same cost. The
   door's counts are the run's real ones; the runner's tokens are not. Owner: the runner's Claude Code parser
   (`cicada-sandbox`), a new proposal or a note in the transcript's docs.
4. **New, a note: a run's session copy holds its requests and Claude Code's totals.** `<out>/session/*.jsonl` of
   Claude Code 2.1.346 has `api-request-blob` records (each request's messages, its `system`-role messages
   included), `api-request` records with the request's parameters, and a `cost-state` record whose `modelUsage`
   counts side requests and searches too. So a run's outputs hold what Claude Code sent, and its `cost-state` is the
   check of the door's count that needs no tokens summed.
5. **New, a note for a kept step:** the suite's 4-minute bound of a test (`TEST_TIMEOUT`) is shorter than a run's
   `PT5M`; the step blocks its worker to wait past it. A kept E2E step after each Claude Code bump (decision 1, not
   taken) would need a bound of its own, and a filter that is not a substring.

The first attempt's finding, the door refusing a `system` message's `output_config`, is fixed by
`door-system-output-config` and no longer open.

No key, raw system prompt, raw request or raw transcript is in this folder. `grep -rlF -f ~/.config/cicada/anthropic.key`
over the scratch folder of both attempts (outputs, SQLite files, door logs, ends, suite logs), the suite's `e2e-logs`
and this folder exited 1.

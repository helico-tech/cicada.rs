# Design

One recorded Claude Code run through the door against the real Anthropic API (R1, the owner's yes on 2026-12-12; the
key K1 given on 2026-12-13 at `~/.config/cicada/anthropic.key`, mode 600). No code changes: the deliverable is
`recording.md` in this folder, as `sandbox-door`'s, and a list of findings. No spec deltas (`skip_specs`): no
behaviour changes.

## Decisions

1. **How it runs.** A scratch step in the builder's worktree, copied from `AgentRunDockerTest`'s door setup
   (`e2e/tests/suite/agent_run_docker.rs`: the suite's agent images, a node hosting `AgentRuns` with `DockerRuntime`,
   a `FolderOutputStore` and an egress network with a route out), with the real `claude-code` image instead of the fake
   and `upstream` `https://api.anthropic.com`; it is not committed. Not taken: an E2E step gated by a variable, which is
   code kept for one run (a later proposal if a check after each Claude Code bump is wanted); the fake upstream of the
   first recording, which saw no real answers.

2. **The key.** `FolderSecrets` on `~/.config/cicada` with `keySecret` `anthropic.key`, so the key is never copied.
   The builder never reads, prints, copies or logs it, and puts it in no environment variable. After the runs it checks
   that no kept file holds it, without printing it: `grep -rlF -f ~/.config/cicada/anthropic.key <dir>` lists no file,
   over the runs' outputs, transcripts, door logs and `recording.md`.

3. **Four runs, at most $0.70 by the door's count.**
   - a. `claude-haiku-5-5`, budget $0.10: a small task with an output schema (read a file of the checkout, answer
     through `submit_result`); ends `completed`.
   - b. `claude-opus-5-5`, the default model, budget $0.40: the same task.
   - c. `claude-haiku-5-5`, budget $0.001: ends `budgetExceeded`.
   - d. `claude-haiku-5-5`, `serverTools` `["web_search"]`, budget $0.10: a task that needs one WebSearch.

   The door refuses a request once the run's cost reached its budget, with no reservation, so a run can pass its budget
   by the requests in flight. The builder runs them one at a time, reads the door's `usage.json` after each, and stops
   and reports when a run passed its budget by more than $0.05 or the total passed $0.80. Not taken: Opus for every
   run (several times the cost for the same checks).

4. **Prices.** The catalog's prices come from Anthropic's live pricing page, fetched by the builder, with the date. The
   API reference (cached 2026-11-03) lists Claude Opus 5.5 at $4 input, $20 output, $0.20 cache read and the 1.25×
   and 2× cache writes, where the agents guide's example and the E2E's `llm_section` say $5, $25 and $0.50 (Opus 5's);
   Claude Haiku 5.5 at $0.10 and $0.50 for prompts up to 100K tokens and $0.50 and $2.50 beyond, a step the door's
   prices cannot express; web search at $10 per 1,000 (`serverToolRequest` 0.01).

5. **What is compared**, per run: the door's `usage.json` (tokens by kind, server tool requests, cost) against the sum
   of the `usage` of the API's answers as the transcript shows them, against Claude Code's own `total_cost_usd`, and
   against the published prices. The owner may compare the Console's cost of the day with the total afterwards; that
   does not block landing.

6. **What else is recorded.** That the answers stream through unchanged (each run's transcript parses and the runs
   end as expected); whether the API answers WebSearch with `pause_turn`, and whether Claude Code then sends the server
   tool's blocks back and the door lets them through (`sandbox-server-tools`); whether a header the door drops matters
   (a run that completes says no); each refusal in the door's log; Claude Code's version in the image.

7. **What is kept.** `recording.md`: the method, the runs, the numbers, the findings; no key, raw system prompt, raw
   request or raw transcript, which stay in the builder's scratch folder. Each finding names the proposal that owns
   it, or is marked new; the builder writes no proposal: the change loop does after landing.

## Breakage

None: no code, docs or contracts change. Handoff: none, unless a finding is the docs' (the example prices of decision
4 are; the change loop passes it on with the findings).

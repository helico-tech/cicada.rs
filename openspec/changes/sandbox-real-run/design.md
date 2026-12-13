# Design

One recorded Claude Code run through the door against the real Anthropic API (R1, the owner's yes on 2026-12-12; the
key K1 given on 2026-12-13 at `~/.config/cicada/anthropic.key`, mode 600). No code changes: the deliverable is
`recording.md` in this folder, as `sandbox-door`'s, and a list of findings. No spec deltas (`skip_specs`): no
behaviour changes.

## Decisions

1. **How it runs.** A scratch step in the builder's worktree, copied from `AgentRunDockerTest`'s door setup
   (`e2e/tests/suite/agent_run_docker.rs`: the suite's agent images, a node hosting `AgentRuns` with `DockerRuntime`,
   a `FolderOutputStore` and an egress network with a route out), with the real `claude-code` image instead of the fake
   and `upstream` `https://api.anthropic.com`, and a time limit of `PT5M` per run. Its source is kept, uncompiled, as
   `recording-step.rs` in this folder (round 1, note 3); it is in no crate. Not taken: an E2E step gated by a variable, which is
   code kept for one run (a later proposal if a check after each Claude Code bump is wanted); the fake upstream of the
   first recording, which saw no real answers.

2. **The key.** `FolderSecrets` on `~/.config/cicada` with `keySecret` `anthropic.key`, so the key is never copied.
   The builder never reads, prints, copies or logs it, and puts it in no environment variable. After the runs it checks
   that no kept file holds it, without printing it: `grep -rlF -f ~/.config/cicada/anthropic.key <paths>` exits 1
   (no match; 2 is an error, not a pass) over the runs' outputs, transcripts, door logs, the node's SQLite file,
   `recording.md` and `recording-step.rs` (note 4).

3. **Four runs, their budgets $0.61 by the door's count.**
   - a. `claude-haiku-5-5`, budget $0.10: a small task with an output schema (read a file of the checkout, answer
     through `submit_result`); ends `completed`.
   - b. `claude-opus-5-5`, the default model, budget $0.40: the same task.
   - c. `claude-haiku-5-5`, budget $0.001, run a's task and schema: the first request passes and costs more than the
     budget, so the next is refused before the answer and the run ends `budgetExceeded` (which replaces only a `failed`
     or `invalidOutput` end, `RunEnd::with_usage`; round 1, B1).
   - d. `claude-haiku-5-5`, `serverTools` `["web_search"]`, budget $0.10: a task that needs one WebSearch.

   The door refuses a request once the run's cost reached its budget, with no reservation, so a run can pass its budget
   by the requests in flight. The builder runs them one at a time and reads the door's `usage.json` after each. A stop rule,
   not a hard limit: it stops and reports when a run passed its budget by more than $0.05 or the total passed $0.80;
   the `PT5M` limit bounds a run whose budget the door did not keep. A run that ends otherwise than expected (a door
   refusal, an API error, the time limit) is a finding, and the next run goes on (B1). Not taken: Opus for every run
   (several times the cost for the same checks).

4. **Prices.** The catalog's prices come from Anthropic's live pricing page, fetched by the builder, with the date. The
   API reference (cached 2026-11-03) lists Claude Opus 5.5 at $4 input, $20 output, $0.20 cache read and the 1.25×
   and 2× cache writes, where the agents guide's example and the E2E's `llm_section` say $5, $25 and $0.50 (Opus 5's);
   Claude Haiku 5.5 at $0.10 and $0.50 for prompts up to 100K tokens and $0.50 and $2.50 beyond, a step the door's
   prices cannot express; web search at $10 per 1,000 (`serverToolRequest` 0.01). The catalog's rule gives each model
   its highest tier (`llm.rs`), which would count Haiku at 5 times the bill; for this comparison the recording gives
   it the tier up to 100K and checks that no request's prompt passed 100K tokens (B3), and the rule is a finding. The
   Opus prices of `llm.rs`'s rustdoc example and the E2E's `llm_section` are code, and the guide's the docs session's:
   the findings name both (note 5).

5. **What is compared**, per run: the door's `usage.json` (tokens by kind, server tool requests, cost) against the sum
   of the `usage` of the API's answers in Claude Code's session copy (`<out>/session/`, each message id counted once;
   the transcript keeps only the `result` totals, B2), against Claude Code's own `total_cost_usd`, and against the
   published prices. The owner may compare the Console's cost of the day with the total afterwards; that
   does not block landing.

6. **What else is recorded.** That the answers stream through unchanged (each run's transcript parses and the runs
   end as expected); whether the API answers WebSearch with `pause_turn` (not seen with one search says nothing of more:
   recorded as not seen, note 2), and whether Claude Code then sends the server
   tool's blocks back and the door lets them through (`sandbox-server-tools`); whether a header the door drops matters
   (a run that completes says no); each refusal in the door's log; Claude Code's version in the image.

7. **What is kept.** `recording.md`: the method, the runs, the numbers, the findings; no key, raw system prompt, raw
   request or raw transcript, which stay in the builder's scratch folder. Each finding names the proposal that owns
   it, or is marked new; the builder writes no proposal: the change loop does after landing.

## Breakage

None: no code, docs or contracts change. Handoff: none, unless a finding is the docs' (the example prices of decision
4 are; the change loop passes it on with the findings).

## Design review

Round 1 (`sandbox-real-run.design.1`, not yet): B1 an unexpected end goes on, run c with a task; B2 the session copy
for the answers' usage; B3 Haiku's tier up to 100K; B4 the proposal aligned. Notes taken: the time limit, `pause_turn`
not seen, the step's source kept, the stricter key check, the other Opus prices. Q1, a spend limit on the key's
Console workspace as a hard cap, goes to the owner as optional: the budgets, the stop rule and `PT5M` bound the runs.
No second round: each fix is the reviewer's own.

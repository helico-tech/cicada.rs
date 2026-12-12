# Design

The fifth piece of the door line (ADR 0097, parts 6 and 7): a run's caller sets its budget, and the run reads what its
door counted (`sandbox-door-budget`'s `/out/usage.json`) into its end, ending `budgetExceeded` when the door refused
for the budget. Version: the unreleased 0.37.0.

## Decisions

1. **A budget in the spec.** `claudeCode` gains `budget` (USD, above 0, at most 6 places, read by the door's own
   `decimal`), inside the harness as it means nothing to a `command` run. The catalog's `LlmBudget` gains an optional
   `max`; a spec's budget above it, or above `default` when the catalog has no `max`, is refused with `llm.budget`.
   `ResolvedLlm.budget` is the spec's, or `default` without one. Not taken: a top-level `budget` a `command` spec would
   have to refuse.

2. **The door's `/out` is kept.** `DoorContainer` keeps its `/out` in `AgentRuns`' output store, under its container
   name, as the agent's container does (`sandbox-door-container` kept none); it goes away as the agent's outputs do.
   After `doorEnd`, a step `doorRead` reads `usage.json` from the store (at most 1 MiB) and journals what it read; a
   missing, unreadable or too large file journals why instead, and the run ends as it would, with no usage (a door
   that did not end in its 2 minutes wrote no final file). Not taken: failing the run, whose agent's work may be done.

3. **Old journals.** `Setup` gains `usage: bool` (`serde(default)`), true in every run this code sets up; `doorRead`
   runs only when it is true, so a run set up by `sandbox-door-container`'s code replays as before if a release holds
   that change without this one.

4. **The usage in the end.** `RunEnd.llm: Option<LlmUsage>`, a type of `cicada-agents` with a schema, read from the
   door's `DoorUsage`: `requests` and `refusals` by rule, each model's tokens (input, output, 5-minute and 1-hour cache
   writes, cache reads) and `costNanoUsd`, the total `costNanoUsd`, and `budgetExceeded`. `RunEnd.usage`, Claude
   Code's own report, stays; the door's is the one counted against the budget.

5. **`budgetExceeded`** (ADR 0097's outcome). A new `RunOutcome::BudgetExceeded`. When the door's usage says
   `budgetExceeded` and the run would end `failed` (any reason but `noEnd` and `door`) or `invalidOutput`, it ends
   `budgetExceeded`, keeping the agent's `code`, `kind`, `message`, `logTail`, results and the usage. A `completed`
   run stays `completed`: its result is valid, and the door bounded the cost anyway. `refused`, `notStarted`,
   `timedOut`, `stopped`, `noEnd` and `door` keep their own outcome and reason. Not taken: `budgetExceeded` over a
   completed run, which would hide a valid result.

## Tests

`cicada-agents`: a spec budget within `max` resolves into `ResolvedLlm.budget`; above `max`, or above `default`
without `max`, is refused (`llm.budget`); 7 places fail. On the fake runtime with a `usage.json` in the door's
outputs: a run whose agent failed and whose usage says `budgetExceeded` ends `budgetExceeded` with the usage; a
completed run stays `completed` with the usage; `noEnd` and `door` keep theirs; a missing or bad `usage.json` leaves
the outcome and has no `llm`; a run set up without `usage` replays without `doorRead`; the end's `llm` matches the
file. E2E (`AgentRunDockerTest`): the Claude Code run of `sandbox-door-llm`'s test ends with `llm` read from the real
output store, its `refusals` holding the fake `claude`'s refused path and wrong token. A spent budget is not reached in
Docker, as no request goes upstream there (`sandbox-door-llm`); the door's own tests refuse past the budget.

## Breakage

- New public items: the `claudeCode` spec's `budget`, `LlmBudget.max`, `RunEnd.llm`, `LlmUsage`,
  `RunOutcome::BudgetExceeded` (`RunOutcome` is `#[non_exhaustive]`). The run's and the door's contract snapshots are
  regenerated (`AGENTS_VERSION` already rose in 0.37.0).
- Handoff: the agents guide, the budget in the spec and the catalog's `max`, `RunEnd.llm` and `budgetExceeded`.

# Design

The fifth piece of the door line (ADR 0097, parts 6 and 7): a run's caller sets its budget, and the run reads what its
door counted (`sandbox-door-budget`'s `/out/usage.json`) into its end, ending `budgetExceeded` when the door refused
for the budget. Version: the unreleased 0.37.0.

## Decisions

1. **A budget in the spec.** `claudeCode` gains `budget` (USD, at most 6 places, read by the door's own `decimal`),
   inside the harness as it means nothing to a `command` run. The catalog's `LlmBudget` gains an optional `max`, which
   the catalog refuses below `default` (round 1, B2). The catalog refuses with `llm.budget` a spec's budget of 0, or
   above `max`, or above `default` when it has no `max`. `ResolvedLlm::new` takes the spec's budget as a third argument
   (`Option`, micro-dollars) and applies the same rule, so a host's own policy gives it as the catalog does (it is
   unreleased, so its signature may change); `ResolvedLlm.budget` is the spec's, or `default` without one. This departs
   from ADR 0097 parts 1 and 2, which put the cost among the spec's `limits` with a maximum per author group: the
   budget only means something to a run with a door, and one cap for the catalog is enough until a host asks for one
   per group (round 1, note 1; Q1, decided in the loop: one cap). Not taken: a top-level `budget` a `command` spec
   would have to refuse.

2. **The door's `/out` is kept.** `DoorContainer` keeps its `/out` in `AgentRuns`' output store, under its container
   name, as the agent's container does (`sandbox-door-container` kept none); it goes away as the agent's outputs do.
   After `doorEnd`, a step `doorRead` reads `usage.json` from the store (at most 1 MiB), with a store error retried 3
   times as `read` does, and journals what it read; a missing, unreadable, too large file, or one whose `format` is not
   1, journals why instead, logged once as a warning when the step is not replaying, and the run ends as it would, with
   no usage (a door that did not end in its 2 minutes wrote no final file; round 1, note 2). Not taken: failing the run,
   whose agent's work may be done.

3. **Old journals.** `Setup` gains `usage: bool` (`serde(default)`), true in every run this code sets up; `doorRead`
   runs only when it is true, so a run set up by `sandbox-door-container`'s code replays as before if a release holds
   that change without this one.

4. **The usage in the end.** `RunEnd.llm: Option<LlmUsage>`, a type of `cicada-agents` with a schema, read from the
   door's `DoorUsage`: `requests` and `refusals` by rule, each model's tokens (input, output, 5-minute and 1-hour cache
   writes, cache reads), `serverToolRequests` (counted by the door already; `sandbox-door-egress` lets server tools
   through, so the wire is set now; round 1, note 3) and `costNanoUsd`, the total `costNanoUsd`, and `budgetExceeded`.
   `RunEnd.usage`, Claude Code's own report, stays; the door's is the one counted against the budget.

5. **`budgetExceeded`** (ADR 0097's outcome). A new `RunOutcome::BudgetExceeded`. When the door's usage says
   `budgetExceeded` and the run would end `failed` with the reason `programFailed`, or `invalidOutput` (how the program
   meets the door's 403: it fails, or ends without its result), it ends `budgetExceeded` with no `reason`, keeping
   every other field of that end: `code`, `kind`, `message`, `logTail`, `usage`, `session`, `model`, `outputs`,
   `lastSeq`, `changes` and `llm` (round 1, B1). Every other end keeps its outcome and reason, with `llm` saying
   `budgetExceeded` where it does: `completed`, as its result is valid and the door bounded the cost anyway; and
   `failed` with `endMismatch`, `container`, `outputs`, `runnerFailed`, `noEnd` or `door`, whose cause is not the
   budget's. Not taken: `budgetExceeded` over any `failed`, which would hide an out-of-memory or a store failure.

## Tests

`cicada-agents`: a spec budget within `max` resolves into `ResolvedLlm.budget`; 0, above `max`, or above `default`
without `max`, is refused (`llm.budget`); 7 places fail; a catalog whose `max` is below `default` fails to load;
`ResolvedLlm::new` with a host's budget applies the same rule. On the fake runtime with a `usage.json` in the door's
outputs: a run whose agent failed (`programFailed`) or gave no valid result and whose usage says `budgetExceeded` ends
`budgetExceeded` with every field but `reason`; a completed run stays `completed` with the usage; `container`, `noEnd`
and `door` keep theirs with `llm.budgetExceeded`; a store error in `doorRead` is retried; a missing, bad or
other-`format` `usage.json` leaves the outcome and has no `llm`; a run set up without `usage` replays without
`doorRead`; the end's `llm` matches the file. E2E (`AgentRunDockerTest`): the Claude Code run of `sandbox-door-llm`'s
test ends with `llm` read from the real output store, its `refusals` holding the fake `claude`'s refused path and wrong
token. A spent budget is not reached in Docker, as no request goes upstream there (`sandbox-door-llm`); the door's own
tests refuse past the budget.

## Breakage

- **BREAKING** (in 0.37.0, already breaking): `HarnessSpec::ClaudeCode` gains `budget`, so host code that builds
  that variant field by field adds it (`crates/cicada-agents/tests/run.rs` does). New public items: `LlmBudget.max`,
  `RunEnd.llm`, `LlmUsage`, `RunOutcome::BudgetExceeded` (`RunOutcome` is `#[non_exhaustive]`), the budget argument
  of `ResolvedLlm::new`. The run's, the agent container's (it holds `RunSpec`) and the door's contract snapshots are
  regenerated; `AGENTS_VERSION` rises once per release, so again if 0.37.0 is released before this lands (round 1,
  notes 4 and 5).
- Handoff: the agents guide, the budget in the spec and the catalog's `max`, `RunEnd.llm` and `budgetExceeded`.

## Design review

Round 1 (`sandbox-door-usage.design.1`, not yet): B1 only `programFailed` and `invalidOutput` become
`budgetExceeded`, every field kept but `reason`; B2 `max` not below `default`, a budget of 0 refused with
`llm.budget`. Notes taken: the departure from ADR 0097's per-group limits stated (Q1, decided in the loop: one cap for
the catalog); `doorRead` retries the store and warns once, `format` checked; `serverToolRequests` in `LlmUsage`; the
breakage of `HarnessSpec::ClaudeCode`, `ResolvedLlm::new`'s budget, the container's snapshot, `AGENTS_VERSION` if
0.37.0 ships first.

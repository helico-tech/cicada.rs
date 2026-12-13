Verdict: not yet

## Blocking

1. Decision 3 covers overspend, not a run that ends unexpectedly (a door refusal of a real answer, an API 400, a timeout): go on, rerun or stop? Run c has no task: without a schema a one-turn answer ends `completed`, not `budgetExceeded` (`RunEnd::with_usage`). Fix: c takes a's task and schema; an unexpected end is a finding, the next run goes on.
2. Decision 5 sums "the usage of the API's answers as the transcript shows them"; the transcript keeps only the `result` totals (`claude_code.rs`). Name the session copy (`<out>/session/`, once per message id) or drop it.
3. Decision 4 leaves Haiku's tier open. `llm.rs` says price the highest ($0.50/$2.50): 5x the bill. Pick the up-to-100K tier; check no request passed 100K.
4. Proposal: one run, at most $1; design: four runs, $0.70, $0.80. Align; call the cap a stop rule.

## Notes

- Name the time limit: PT2M may be short for Opus, and a cut answer counts up to about $10 there.
- One search rarely gives `pause_turn`; say what "not seen" concludes. A block sent back shows as a door refusal.
- Keep the scratch step's source, uncompiled, in the change folder, for the code review and the next recording.
- Key check: an empty line in the key file matches all, a CR none; grep's exit 2 lists nothing too. Require exit 1; add the SQLite file.
- `llm.rs`'s rustdoc and the E2E's `llm_section` also price Opus 5.5 at $5/$25; name their owner.

## Questions

- Q1: A spend limit on the key's Console workspace as a hard cap? My pick: yes, $2.

## Not checked

Nothing run. Live prices (the design's match the claude-api skill's table of 2026-11-03). Claude Code's session format, its answer to a 403 or `pause_turn`.

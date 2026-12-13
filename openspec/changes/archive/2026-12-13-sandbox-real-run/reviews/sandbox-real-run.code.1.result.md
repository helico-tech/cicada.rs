Verdict: fix needed

## Blocking

1. `openspec/changes/sandbox-real-run/docs-handoff.md:18-19` cites the first attempt's finding numbers. It says the
   code prices are "`recording.md`, finding 2" and the highest-tier rule is "finding 3". At head, `recording.md`
   numbers them 1 and 2, and its finding 3 is the runner's usage. So the handoff points the docs session at the wrong
   findings. To see it: `git diff a3063819 fc9f90ec -- openspec/changes/sandbox-real-run/docs-handoff.md` (only line 7
   changed). Fixed: "finding 1" and "finding 2".

## Notes

1. The handoff covers the TOML and the "about $13 a cut" note. It does not cover `docs/guide/agents.md:783`
   ("$10 + $3.20 = $13.20") or `:791` ("$105.60 at the rates above"), which use the same Opus 5 rates. At the page's
   prices they are $10.56 and $84.48. Name them, or say to leave them.
2. `recording-step.rs:48` hard-codes this session's scratchpad path, which will be gone. A rerun must change it.
3. The proposal and design say the budgets total "$0.61"; they total $0.601. This predates the change.

## Checked

- Numbers: I re-priced each run's tokens at the table's prices. a $0.003630235, b $0.1042742, c $0.001020315 and
  d $0.01351955 (search included) all match to the nano-dollar. The total is $0.1224443. c's overrun is $0.000020315.
  d's side request ($0.011545) plus its main loop (8 input, 443 output) gives the door's 13,693 input and 796 output.
  The price ratios (1.25x, 2x, 0.05x/0.1x, Haiku's 5x step) hold. Finding 1's old prices match `llm.rs:72-77` and
  `agent_run_docker.rs:456`.
- Key: `grep -rlF -f` exited 1 over the folder at both commits, both diffs and the builder worktree's folder.
- No raw request, system prompt or transcript: only names of record kinds. The worktree is clean.
- Tasks are ticked. `openspec validate --strict` passes.

## Not checked

- The run facts in the scratchpad: durations, request counts, the 19,941-token prompt, the session-copy sums and the
  version. I was told not to open the raw recordings.
- No Docker, no E2E, and the step was not compiled.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

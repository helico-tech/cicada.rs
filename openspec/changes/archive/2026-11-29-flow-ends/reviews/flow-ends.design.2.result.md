Verdict: not yet

Round 1's six blockers are resolved.

## Blocking

1. **Specs left contradicting** (specs deltas). These existing requirements still state the old rules, and archiving keeps them:
   - flows "A flow is hosted…" and "The public step API…": `run` returns `HandlerResult`, state `FlowState<F::Input>`.
   - flows "Run state has a stable journal representation": six fields, four statuses.
   - flows "The first latched outcome…", scenario "Swallowed step failure": the error "still fails the turn".
   - flow-finalizer "Cleanup failures…", scenario "Exhausted…": the run "stays cancelling".
   Add MODIFIED deltas for each.
2. **Cleanup lost after a failure, not named** (D5, D6, ADR Consequences). Today `Cancel` on a stalled run runs `on_cancel`. A `failed` run ignores `Cancel`. `run` cannot compensate either, because the latch wins over a caught step error. Nothing frees a failed run's resources. Name this break, and give the workaround in the handoff: a step returns its business error as data.

## Notes

- The spec and the ADR say "a step's error it passes on". D3 counts a latched error even when the flow catches it. Use D3's wording.
- `retry: None` (an operator retry) is not covered. Say "last attempt".
- An output that encodes as `null` (`()`, `None`) reads back as no output. Say so, for flow-request-target's `Start` to an ended run.
- ADR 0031 and 0044 need "Partly superseded by ADR 0080" in their Status, like ADR 0035. flow-request-target's Impact still says "upgrades together".
- D7 names no hold on a release between the two changes.

## Owner questions

- Q1: Should `Cancel` on a run that failed in main still run `on_cancel`? My pick: no, name it.

## Not checked

E2E, the otel test, and every doc block. `openspec validate --strict` passes.

Verdict: not yet

## Blocking

1. **A route can get no answer it can take** (decisions 1, 2, 6). (a) Placement: `Gone` removing a holder granted from the line before its `Notify` ran leaves the route with neither `granted` nor `gone`; the main wait and the cleanup's Cancel-then-wait never end. (b) A timed-out or `wait_first`-lost wait is closed: ADR 0044 accepts no later reply, and repeats answer the first request, so the run never learns its grant and holds it until deleted. Yet decision 1 advises a deadline. (c) Bad input refused for good hangs the cleanup wait too. No scenarios. I would answer an unnotified route holder `gone` (TellGone carries the route), drop the deadline advice, and specify the stranded grant.
2. **Decision 5 reverses ADR 0058 silently.** 0058 keeps a deleted holder's permit because its outside work may still run; a deleted run leaves its container running (ADR 0085), so freeing can overbook. State the reversal and risk in ADR 0091 and the spec, or drop the holder half (a deleted waiter is already freed by its failed `Notify`).
3. **permit-pool spec contradictions.** `cancelled` goes in the Cancel's commit, but ADR 0058 and "An undelivered grant comes back" send other notices by `Notify`. "Every Acquire is answered…" (repeated waiter: `queued`) and "Audit asks every request…" also change. Add MODIFIED blocks; name the exception in ADR 0091.

## Notes

- Docs handoff misses architecture.md's cicada-actors row, actors.md line 500, and the maintenance window.
- Make both kind enums `#[non_exhaustive]`.
- Both/neither decoding and unwatching lack spec scenarios.
- `cancelled` needs the request's stored headers and correlation id.

## Questions

- Q1: Must Factory bound its wait? Then a same-run repeat must re-point the route.
- Q2: Does Factory delete runs uncancelled?

## Not checked

No build or tests. `openspec validate --strict` passes.

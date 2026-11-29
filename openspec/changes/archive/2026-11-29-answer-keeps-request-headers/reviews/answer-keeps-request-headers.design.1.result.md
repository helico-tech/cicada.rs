Verdict: not yet

## Blocking

1. **Trace context overridden** (design, decision 2). A send's own header wins (`turn.rs`, `with_turn_headers`), so a stored `traceparent` on a grant, `JobStart` or `JobGraphEnd` replaces otel's: the answer becomes a child of the requester's old span, not of the turn sending it. That contradicts `docs/architecture.md` (Telemetry) and the `cicada-otel` crate doc; "Docs this breaks" omits it. Simpler: set the stored headers and correlation id only on the self-step (permits/placement `Notify`, `TellGone`; job graph `Dispatch`, `Report`, `SendCancel`); CopyHeaders and otel then carry them onto the answer. Name the direct path: an outside `Report`.

2. **Request without the header** (permit-pool spec, "State from before the change"). The answer does not set `work-id`, so CopyHeaders adds the releaser's; `SendOptions` has no opt-out. "Carry no stored headers" hides that. Decide: accept and say so in spec and docs (my pick), or a core opt-out (crate `cicada`, out of scope).

3. **"The message that created the run"** (job-graph spec, decision 1). A create is no message (`turn.create`, then `Start`), and `Start` may repeat. Decide: the first `Start` fills them, or later ones too; and whether a create may set the fields.

## Notes

- Limits, asked by the proposal: 64 × 4 KB headers for up to 2,000 entries is ~500 MB of state. Cap it or argue.
- `TellGone` runs after the holder is removed: say headers travel as message headers, not payload (else the message contract changes).
- `JobCancel` is not named.
- Handoff misses `docs/guide/design.md` (work-id paragraph naming permit pool and placement) and `docs/guide/core.md` line 435.
- Debouncer "right already": an operator's manual `Flush` stamps the operator's headers.

## Questions for the owner

None.

## Not checked

No build or tests. Batcher, topic, event, heartbeat watch, node down, supervisor, dead letters: spot-checked only.

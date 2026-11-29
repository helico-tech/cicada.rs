Verdict: not yet

Round 1: all handled, except finding 1's outside `Report` and non-W3C trace headers.

## Blocking

1. **Outside `Report`** (job-graph spec, decision 1). Anyone may send `Report`, and `report()` sends `JobGraphEnd` in that sender's turn, with the sender's work id. "Whatever message's turn sends them" is false there, and no scenario covers it. Set the stored headers and correlation id on that send directly (safe without trace context; my pick), or narrow the spec and add the scenario.
2. **Crates line vs `observer.rs`** (decision 4, Impact). The `CopyHeaders` doc is in crate `cicada`, and `turn-span-headers` changes that same file. With `Crates: cicada-actors`, `status.py` may build both at once. Add `cicada` to the line.
3. **Other propagators** (decision 2). `with_propagator` allows B3/Jaeger headers. They get stored and win on the self-send: round 1's trace break for those hosts. Name it as a known limit in spec and docs, and drop `cicada-link-*` too.

## Notes

- The proposal still says the actor "sets them on its answer". The job-graph requirement title says "the message that created it".
- Bound: say bytes, and whether it stops or skips at the limit. Log a dropped header: a long `work-id` silently becomes the releaser's. Say whether `check()` refuses created state with bad headers: one fails the self-send, and so the whole `Release`.
- Say "`Start` fills them while both are empty", and whether a create may set them. A repeated `Acquire`/`Ask` keeps the first headers.
- New pub fields on five all-pub structs break hosts' struct literals: put that in the BREAKING line.
- Placement's `Gone` test is listed twice.

## Questions for the owner

None.

## Not checked

No build or tests. Otel from its docs only. Of the survey, I re-checked only the debouncer.

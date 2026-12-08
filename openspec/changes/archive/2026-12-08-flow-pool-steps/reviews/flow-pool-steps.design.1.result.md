Verdict: not yet

## Blocking

1. **Wrong ADR 0093 reader.** Decision 5 and Docs (permit pool bullet) name `FlowState::reply::<PermitNotice>(id)`. ADR 0093 calls it `selected_reply`; `reply` is the caller-route field (ADR 0081), so a handoff block from this does not compile.
2. **Spec and design disagree on `cancel_flow`.** flow-child-helpers spec: "the kept outcome without a send when a closed main wait selected it". Decision 11 uses `MainReply::Replied`, which also covers a first-wait loser whose outcome came before the close. Built to the spec, that case sends `Cancel`, then waits on a request a closed main wait names: the cleanup fails for good. Word the spec as `MainReply::Replied`.

## Notes

1. `release`/`give_back` name the message id in `Release`/`Cancel`. A pool request written by hand under the same `id` (today's recipe, `acquire_with(own_id)`) passes their check, and they name the wrong ID: a silent leak, or a cleanup waiting forever. Take `Release`'s ID from the answer (`request`, `holder`); rustdoc: both pair only with `take_*`.
2. `cancel_flow` does not check `create: child`, though the proposal says "child flow": with `Target::create` of a run that has another caller (`Start` refused), that run is cancelled. Check or document. Its id limit (93, `:cancel`) is unstated.
3. The suffixes and the request-ID choice live in saved journals: rustdoc should say they never change.
4. Decision 11's "deleting the parent deletes a `Target::child` run; the child's cleanup runs" reads as if a delete runs the cleanup. Reword.
5. flow-child-helpers Order names `client-wait-state`, archived; name `pool-ensure`.

Fits ADR 0091 (one answer, `Cancel` then wait, `Release` after a crossing grant), ADR 0092 and ADR 0093 (one entry per turn).

## Owner questions

None.

## Not checked

No build or tests. ADR 0044/0081 and flow-step-attempt's design in part. Pool ordering of a request against the cleanup's `Cancel` under retries.

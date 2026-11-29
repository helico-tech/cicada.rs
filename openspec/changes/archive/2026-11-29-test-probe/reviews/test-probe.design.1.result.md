Verdict: not yet

## Blocking

1. **The test for "handled twice" proves nothing.** design.md, Tests: `claim_and_abandon` only claims (`store.claim_due`); it never runs a handler. The probe then sees one run, so a probe without dedup passes too. The "or a reply that fails its first commit" leaves the method open. Pick one: send the message with a `RetryPolicy` of 2 attempts to a probe whose closure answers `to_sender` on a message from outside an actor. The handler runs twice with the same message id, `received()` has one entry, and the outcome shows 2 attempts. Drop `claim_and_abandon`.
2. **Error paths with no scenario.** Decision 7 names three causes: a value that does not encode, no sender, and an address the registry refuses. The spec has a scenario only for no sender. The Tests cover two and skip the refused address. Add spec scenarios for "does not encode" and "refused address", or drop the refused address from Decision 7. Also say that a reply to an instance that does not exist fails at commit, not as the probe's `HandlerError` (`Turn::send_raw` docs: "the recipient must exist at commit").
3. **The proposal contradicts the design.** The proposal's What Changes says "Tests read what a probe received through `TestActors`". The design says `probe.received()`. Impact still says "and in `cicada::testing` … if that is where it lives". Fix the proposal to match the design.

## Notes

- Decision 2's reason is wrong: `run_due_turns` runs each turn with `tokio::spawn`. Records stay deterministic only because it waits for every turn before it returns. So the record and the closure must be `Send + Sync`. Fix the text.
- A message that cannot be decoded never reaches `handle`, so `received()` never shows it. Say this in the docs handoff.
- `ProbeReply::to`/`to_sender` take any `Serialize`, so "does not encode" also means "not a tagged family". That is good: it is what makes the test possible.

## Owner questions

None.

## Not checked

I built nothing. I did not check that `Received<M>` fields compile against the real types, or how the docs handoff should word the change.

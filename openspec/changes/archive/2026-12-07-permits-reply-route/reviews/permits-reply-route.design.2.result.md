Verdict: not yet

The round-1 fixes hold in design.md, ADR 0091 and the specs. I checked them against permits.rs, placement.rs and flow.rs. What is left is stale text. No design change is needed.

## Blocking

1. **Stale text contradicts the design.** Fix it to match decisions 1, 2 and 4.
   - permits proposal: `acquire_with(request, reply)` and its `|reply| …` example. Decision 1 has `acquire_with(&id)?`, which returns the builder.
   - placement proposal: `ask_with(holder, needs, reply)`, the same. It also says "never `gone`" and lists "telling a route of `gone`" as out of scope, which contradicts decision 4 and the MODIFIED Gone requirement. The `TellGone` change is missing.
   - Both ADDED reply-route requirements and both proposals say "exactly once: `granted` or `refused`". `cancelled` is missing (and `gone` for placement). A test of that sentence fails for a cancelled route.

## Notes

- Permits spec: only a `Stopped` sent as a notification frees anything (placement's `turn.message().notification` guard). Add a scenario for a forged one.
- Cleanup guidance (handoff and rustdoc): call `Cleanup::main_reply`. If it is `Open`, send Cancel, then wait. If it is `Replied(granted)`, send Release. A wait on a request that a closed main wait names is refused.
- The two "carries the headers" requirements say the headers go on a step message. `cancelled` sets them on the reply itself. That works, because a header the send sets wins over CopyHeaders, but name it as an exception.
- Rustdoc: a route that reuses a request ID held by an actor or another run never gets an answer. Use one ID per run.
- Add a scenario: an old stored state (`messageType` only) decodes.

## Questions

None.

## Not checked

No build or tests. I did not read Factory's agent-run.md. `openspec validate --strict` passes for both changes.

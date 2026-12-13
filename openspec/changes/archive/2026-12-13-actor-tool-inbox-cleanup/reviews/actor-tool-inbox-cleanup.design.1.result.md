Verdict: ready for tasks

## Blocking

None.

## Notes

1. **The drop test cannot fail on today's code** (design.md, Tests). The memory store uses `std::sync::Mutex`, so one poll of today's `call` likely runs create, `expire` and the target send. A "store or system wrapper" is impossible in `tests/`: `ActorTools` takes a concrete `ActorSystem`, and `Backend` is private (ADR 0018). tasks.md: poll once, drop, advance by the limit plus 600 s, assert the inbox is gone,; it checks only the new code. For the read test, a stand-in `cicada.tool-inbox` type (like `NoExpiryInbox`) can write a state that does not decode.
2. **A node stop is only partly covered** (decision 1; proposal Why). The spawned task ends with the runtime, and the App closes the store after the cut-off. A crash between create and send still leaves an inbox for good. Name this gap instead of claiming "a node stopping" is covered.
3. **Changelog.** `ActorTools` is in 0.37.0 `Added`, which is unreleased. Amend that entry, which quotes the timeout text, instead of adding a `Fixed` entry.
4. **Docs.** `docs/guide/agents.md` has no `ActorTools` section yet. The docs session will write one from sandbox-actor-tool's handoff, whose list of errors lacks the new text. This change's handoff should add it. So should the rustdoc "A call." of `ActorTools`.
5. **Panic text** (decision 1). "The tool error of a setup that failed" could mean `could not create its inbox` or `could not start its call`. Pick one, and say whether a cancelled `JoinError` gets the same.

## Questions for the owner

- Q1: Accept that a crash between create and `expire` leaves an inbox for good? My pick: yes, and name it in the design.

## Not checked

No build or tests run. The single-poll claim comes from reading the code. ADR 0097 was only grepped.

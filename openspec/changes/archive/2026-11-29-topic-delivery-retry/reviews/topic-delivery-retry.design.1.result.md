Verdict: not yet

Blocking

1. Wrong upgrade path, and the host break is not named (design.md, decisions 1 and 6). "A maintenance window or a new type name" does not fit: `Topic::TYPE` is the fixed `cicada.topic`, so hosts cannot pick a versioned name. Only a maintenance window works, as the 0.25.0 placement step in upgrading.md says. That window deletes every topic: its subscriber lists and any pending `Publish` or `Deliver` are lost, and hosts must create the topics again and subscribe again. Decision 1 turns down a per-topic policy because "a field breaks every host anyway". But that is only a compile break; this pick costs a data reset. Fix: correct decision 6, state this cost, and keep or change the pick with that cost in view (see Q1).
2. Open decision in a stored format (decision 3). The shape of `retries` (a map keyed by address, or a list of `{subscriber, retry}`) is left to the builder. It is part of the state contract, and changing it later means another maintenance window. Settle it now. I would pick the list: an address is not a schema'd map key.

Notes

1. A retried turn at the subscriber gets a later `deliverAt`, so later messages overtake it (G5). Per-subscriber order breaks then too. Name this in the `TopicActor` rustdoc and in the handoff: the guide line "order holds unless a delivery is retried" now has two causes.
2. Wire form: like `DebouncerMsg::Submit`, `Subscribe` will encode `"retry": null`. The existing assertion in `wire_formats.rs` changes. Say whether that is intended or whether to use `skip_serializing_if`.
3. `sample-service/tests/contracts/cicada.topic.json` and `contract-texts.json` change too, and the design does not name them.
4. The handoff should also cover actors.md line 163 (`Subscribe { subscriber }`) and node-down step 3.
5. The spec has no scenarios for `Unsubscribe` or a drop removing the policy, or for old state decoding. The tests in design.md cover them; add them as scenarios.

Questions for the owner

Q1. Is a data reset of every topic acceptable for this, or is a per-topic policy in the host (compile break only, no contract change) enough for Factory? My pick: per-subscriber, if Factory can re-subscribe in its maintenance window.

Not checked

I built and tested nothing. I did not read the ADRs one by one (the change names none) and did not check the later proposals beyond container-pull-policy.

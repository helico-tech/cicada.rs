# Design

`cicada.topic` sends each subscriber its copy with `SendOptions::new()` (`deliver` in `topic.rs`), so a subscriber's
handler that fails once ends that message failed, in dead letters. Factory's outlets call outside systems and need
retries. The topic's own `Deliver` self-sends already use the crate's shared policy (`supervisor::retry_policy`); this
change is about the send to the subscriber. The owner's standing autonomy for Factory's line (A1) covers these picks.

## Decisions

1. **Per subscriber, given in `Subscribe`.** `TopicMsg::Subscribe { subscriber, retry: Option<RetryPolicy> }`, with
   `#[serde(default, skip_serializing_if = "Option::is_none")]`, so `{"type":"Subscribe","subscriber":"worker/a"}`
   still decodes, with no retry, and a `Subscribe` without one encodes as before. The subscriber
   knows whether its handler calls something flaky; one topic can serve a fast in-process subscriber and a slow outlet.
   Not taken: one policy for the whole topic type in the host's `TopicActor`. It needs no contract change, so no topic
   is lost; it breaks only compilation (`TopicActor` is a unit struct that hosts write as a value), and it cannot tell
   subscribers apart. The cost of this pick is decision 6's maintenance window; it is taken because the same release
   already needs one for `cicada.permits`, `cicada.placement` and `cicada.job-graph` (`answer-keeps-request-headers`),
   so hosts pay for one window, not two (design review 1).
2. **Default: none, as today.** A subscriber that asks for nothing keeps today's behaviour: one try, then failed.
   Not taken: the shared policy by default. It would change every existing topic's failure timing without anyone
   asking.
3. **Stored with the subscriber, read at delivery.** `TopicState` gains `retries`, the policy of each subscriber that
   has one: `retries: Vec<SubscriberRetry>`, where `SubscriberRetry { subscriber: ActorAddress, retry: RetryPolicy }`,
   at most one entry per subscriber, `#[serde(default, skip_serializing_if = "Vec::is_empty")]`. The shape is fixed
   here, since it is part of the state contract (design review 1). `subscribers` stays as it is, so old state decodes.
   `deliver` reads the subscriber's policy from the state in the `Deliver` turn and sets it on the send
   (`SendOptions::retry`), so a policy changed between publish and delivery applies. `Deliver` itself does not change.
4. **`Subscribe` again replaces the policy; `Unsubscribe` removes it.** A repeated `Subscribe` keeps the subscriber's
   place in the order and sets its policy to the new value, `None` included. When the topic drops a subscriber after a
   failed `Deliver`, its policy goes too.
5. **Constructors.** `TopicMsg::subscribe(subscriber)` and `TopicMsg::subscribe_with_retry(subscriber, policy)`, so a
   host need not write the variant's fields. The examples and tests use them.
6. **BREAKING: the contract of `cicada.topic` changes** (its message and state schemas), and a struct literal of
   `TopicMsg::Subscribe` must add `retry`. A node requires exact contract equality, and the type name `cicada.topic` is
   fixed, so the only path is a maintenance window, as for 0.25.0's placement pool: stop every host of the type, delete
   its topics and then the type, start the new hosts, create the topics and subscribe again. Subscriber lists and
   pending `Publish` and `Deliver` messages are lost (design review 1). It ships with `answer-keeps-request-headers` in the next minor, after 0.27.1, so one window covers both.
7. **Order per subscriber.** A retried turn at the subscriber runs at a later time, so later deliveries can overtake it.
   The topic's rustdoc and the guide say so, next to the existing note on a retried `Deliver`. No ADR: the retry
   policy is the core's existing one, and no guarantee changes.

## Tests

With `TestActors` on virtual time: a subscriber with `max_attempts = 3` whose handler fails twice gets the message on
the third try and nothing reaches dead letters; one without a policy fails at once, as today; a `Subscribe` again with
`None` removes the retry; `Unsubscribe` removes the policy from the state, and so does the topic dropping a subscriber
after a failed `Deliver`; old state without `retries` decodes; `Subscribe` without `retry` decodes and encodes as before
(`tests/wire_formats.rs`).

## Docs this breaks

`docs/reference/contracts/cicada.topic.json` and the sample service's snapshots
(`sample-service/tests/contracts/cicada.topic.json`, `sample-service/tests/contract-texts.json`), regenerated with
`CICADA_UPDATE_CONTRACTS=true`, part of the change. Since it touches `sample-service/`, its gate runs with E2E. No
doctest writes `TopicMsg::Subscribe` with fields; `examples/src/node_down.rs` does, and the builder changes it to the
constructor. The docs handoff asks for: the retry of a subscriber in the actors guide's topic part (also near line 163)
and the node-down part's step 3; the order note of decision 7; and the upgrade guide's maintenance window for the topic
contract (with the 0.28.0 step of `answer-keeps-request-headers`).

# Docs handoff for topic-delivery-retry

Version: 0.28.0 (**BREAKING**), released together with `answer-keeps-request-headers`. Refresh the dependency pins of
`docs/how-to/install.md` once it is published.

## What changed

- `TopicMsg::Subscribe { subscriber, retry: Option<RetryPolicy> }`: a subscriber may give a retry policy. New
  constructors `TopicMsg::subscribe(subscriber)` (no policy) and `TopicMsg::subscribe_with_retry(subscriber, policy)`.
  On the wire `retry` is optional and left out when absent, so `{"type":"Subscribe","subscriber":"worker/a"}` still
  decodes, with no retry, and encodes as before.
- Default: none. A subscriber that gives no policy keeps the old behaviour: one try, then the message ends `failed`.
- The topic stores the policy in `TopicState::retries: Vec<SubscriberRetry>` (`SubscriberRetry { subscriber, retry }`,
  at most one per subscriber, left out of the JSON when empty; `TopicState::retry_of(subscriber)` reads it). Each
  `Deliver` reads the policy when it runs and sends the subscriber's copy with it, so the subscriber's failed turns are
  tried again before the message fails and reaches dead letters. A policy changed between a publish and its delivery
  applies to that delivery.
- A repeated `Subscribe` keeps the subscriber's place and replaces its policy, `None` included. `Unsubscribe`, and the
  topic dropping a subscriber after a rejected delivery, remove it.
- Order: a retried turn at the subscriber runs later, so later deliveries can overtake it. One subscriber still gets
  messages in publish order when nothing is retried.
- The message and state schemas of `cicada.topic` change, so its contract hash changes. The type name is fixed, so the
  only path is a maintenance window (subscriber lists and pending `Publish` and `Deliver` messages are lost).

Proof: `crates/cicada-actors/tests/topic.rs`, section "A subscriber's deliveries can be retried" (a subscriber with 3
attempts that fails twice; no policy fails at once; subscribe again without a policy keeps the place; unsubscribe and
a dropped subscriber remove the policy; old state); `crates/cicada-actors/tests/wire_formats.rs` (`Subscribe` with
and without `retry`, the state with `retries`); unit tests in `crates/cicada-actors/src/topic.rs`; the doctests of
`TopicMsg::subscribe` and `TopicMsg::subscribe_with_retry`. `examples/src/node_down.rs` now uses
`TopicMsg::subscribe`.

## 1. A subscriber's retry in the topic part

**Where.** `docs/guide/actors.md`, `Topic`, the paragraph that starts `Create TopicState::default(), send Subscribe {
subscriber }`.

**Text.** Replace `send Subscribe { subscriber }` with `send TopicMsg::subscribe(subscriber)`. Add: a subscriber whose
handler calls something flaky (an outside API, a disk that can fill) subscribes with
`TopicMsg::subscribe_with_retry(subscriber, policy)` (from 0.28.0). Each delivery to it is sent with that policy, read
when the delivery runs, so a failed turn is tried again before the message fails into dead letters; without one, a
failed turn fails the message at once, as before. Subscribing again replaces the policy (`subscribe` removes it) and
keeps the subscriber's place; unsubscribing removes it.

**Caveats.** Extend the order sentence (`Per-subscriber publication order holds unless a delivery is retried.`): this
also holds for a retried turn at the subscriber, which later deliveries can overtake.

## 2. Node-down step 3

**Where.** `docs/guide/actors.md`, `Node-down alerts`, step 3.

**Text.** `subscribe the receivers with TopicMsg::subscribe(receiver)`, or `TopicMsg::subscribe_with_retry` for a
receiver that calls an outside system.

## 3. Upgrade step: the topic contract

**Where.** `docs/how-to/upgrading.md`, the `## Upgrade to 0.28.0` section of `answer-keeps-request-headers`'s handoff.

**Text.** The contract of `cicada.topic` changes too (`Subscribe` gains `retry`, the state `retries`). In the same
maintenance window: stop every host of the type, delete its topics and then the type, start the new hosts, create the
topics and subscribe again; subscriber lists and pending `Publish` and `Deliver` messages are lost. In Rust, a literal
`TopicMsg::Subscribe { subscriber }` becomes `TopicMsg::subscribe(subscriber)` (or add `retry: None`), and a
`TopicState` literal adds `retries: vec![]`.

## Blocking

None. No guide doctest writes `TopicMsg::Subscribe` with fields; the only use, `examples/src/node_down.rs`, now calls
the constructor.

## Status

The three items are proposed text; no protected prose is written. Checks run: `cargo fmt --all --check`; `cargo clippy
-p cicada-actors -p cicada-examples -p cicada-sample-service --all-targets --all-features -- -D warnings`;
`CICADA_UPDATE_CONTRACTS=true CICADA_UPDATE_OPENAPI=true cargo test --workspace` (3898 passed, 0 failed); then without
the variable `cargo test -p cicada-actors --test wire_formats` (31 passed), `cargo test -p cicada-sample-service` (38
passed), `cargo test -p cicada-examples --test docs` (11 passed) and `cargo test -p cicada-actors --all-features` with
PostgreSQL (818 passed, 0 failed); `openspec validate topic-delivery-retry --strict` (valid). Not run: the E2E class
`SampleExecutorTest`, as no E2E test uses the topic.

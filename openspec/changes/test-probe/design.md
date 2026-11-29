# Design

A test of one actor needs fakes for its neighbours. Today each fake is a hand-written `impl Actor` with the same ref,
as `FixedPricing` and `RejectingPricing` in `examples/tests/reply.rs`. A probe is that fake, ready-made: it records
what arrives and can answer with a reply. It lives in `cicada-test` and needs no change to `cicada` or to the runtime.
The owner's standing autonomy covers these picks.

## Decisions

1. **`cicada_test::Probe<R: ActorRef>`, an `Actor` with `Ref = R`**, hosted like any type:
   `node.host(probe.clone())`. `Probe` is `Clone`; clones share one record. It lives in `cicada-test`, not in
   `cicada::testing`, because the proposal rules out core API changes. Not taken: `TestActors::probe::<R>()` (a new
   method on a core type); an extension trait on `TestActors` (one more import for no gain).
2. **Records live in memory shared with the test**, not in the probe's state. `probe.received()` reads them without
   `await` and without naming an instance. `TestActors` runs each due turn as its own task and waits for all of them,
   so the record is deterministic on virtual time; the shared record and the reply closure are `Send + Sync`. Not taken: the probe's own state read with `test.state` (forces a probe
   state on every `create`, needs the instance ref and an `await` for each read, and adds nothing a test needs).
3. **`type State = serde_json::Value`, never written.** Any initial state decodes, so a test swaps the real actor for
   a probe and keeps its `create` calls (`test.create(&Pricing, &NoState {})`). Not taken: `NoState` (refuses the real
   actor's state).
4. **One entry per message, in order of first arrival.** The probe keeps the store `Message` of each handler run, keyed
   by message id; a run of the same message again (a turn that did not commit) replaces its entry. `received()`
   decodes each entry again as `R::Message`, so the family needs no `Clone`. Not taken: one entry per run (a rerun
   would look like a second message).
5. **`Received<M>`** has public fields `message: M` (decoded), `from: Option<ActorAddress>`, `to: ActorAddress` (the
   probe instance) and `correlation_id: Option<String>`. Not taken: handing out the raw store `Message` (tests then
   decode by hand, which is the work this change removes).
6. **Replies: `Probe::replying(|r: &Received<M>| -> Option<ProbeReply>)`**; `Probe::new()` only records. A reply is
   built with `ProbeReply::to_sender(&value)` or `ProbeReply::to(address, &value)`; the closure takes the address from
   the message itself when the protocol carries one (for example the `to` of a `ReplyRoute::Actor`). The value is any
   family tagged with `#[serde(tag = "type")]`, encoded with `message::encode` and sent with `Turn::send_raw`. It
   carries the request's correlation id, or the one set with `.correlation_id(id)` (the `correlation` of a
   `ReplyRoute::Actor`). Not taken: a closure that gets the `Turn` (exposes the runtime to a one-line answer); a
   dependency on `cicada-actors` to answer a `ReplyRoute` directly (a flow route needs the flow's reply encoding,
   and `cicada-test` stays below `cicada-actors`).
7. **A reply that cannot be sent fails the turn**: a value that does not encode, `to_sender` for a message without a
   sender, or an address the registry refuses. The handler returns a `HandlerError` naming the cause, so the test sees
   it in `test.failures()`. The message stays recorded. A reply to an address of a missing instance is not a probe
   error: like any send, it fails the turn at commit. A message that cannot be decoded as the ref's family never
   reaches the probe, so `received()` does not show it; the docs handoff says so. Not taken: skipping the reply silently (a broken test passes).
8. **No refusal or turn failure on purpose.** A refusal in a protocol is an ordinary reply (`QuoteRejected`), which
   `ProbeReply` covers. A target whose turn fails, times out or panics is written as a hand-written fake, as today.
   Not taken: a closure that returns `Result` (one more shape for a rare case).
9. **No ADR, no wire change, no contract.** A probe's contract hash differs from the real type's (another state
   schema); a probe belongs in a test store, as the design guide says of every fake. CHANGELOG: an Added line.

```rust
let pricing = Probe::<Pricing>::replying(|r| {
    let PricingMsg::QuoteRequest { sku, quantity } = &r.message;
    Some(ProbeReply::to_sender(&PricingReply::Quote {
        sku: sku.clone(),
        quantity: *quantity,
        unit_price_cents: 125,
        total_cents: 125 * i64::from(*quantity),
    }))
});
let probe = pricing.clone();
let test = TestActors::builder().with(move |node| node.host(probe).host(CartActor)).build().await?;
test.create(&Pricing, &NoState {}).await;
test.create(&cart, &CartState::default()).await;
test.send(&cart, CartMsg::AddItem { sku: "apple".into(), quantity: 3 }).await;
test.run_until_idle().await;
let received = pricing.received();
assert_eq!(received[0].message, PricingMsg::QuoteRequest { sku: "apple".into(), quantity: 3 });
assert_eq!(received[0].from, Some(cart.address()?));
```

## Tests

`crates/cicada-test/tests/probe.rs`, on `#[tokio::test(start_paused = true)]`: a probe records messages from two
senders and from outside an actor in arrival order, decoded, with sender, instance and correlation id; it accepts any
initial state; `Probe::new()` sends nothing; a reply goes to the sender with the request's correlation id, or to an
address taken from the message with its own correlation id; `to_sender` without a sender and a value that does not
encode each fail the turn with a named cause; a message whose turn runs twice is recorded once: send it from outside an actor with a retry policy of 2 attempts to a probe that answers `to_sender`, so the first turn fails (no sender) and the second runs with the same message id (design review 1). `examples/tests/reply.rs`
replaces `FixedPricing` and `RejectingPricing` with probes and asserts what the pricing probe received.

## Docs this breaks

No doctest or link. `docs/guide/design.md` "Ports and fakes" names `FixedPricing` and `RejectingPricing`, which this
change removes. The docs handoff asks for that paragraph to show the probe and keep the hand-written fake for failing
or slow targets, and for a probe section in the testing part of `docs/guide/core.md`.

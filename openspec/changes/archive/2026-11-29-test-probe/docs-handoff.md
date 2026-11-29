# Docs handoff for test-probe

Version: 0.28.1. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

- `cicada-test` exports `Probe<R: ActorRef>`, `Received<M>` and `ProbeReply`. A probe is an `Actor` with `Ref = R`
  that a test hosts in place of the real type: `TestActors::builder().with(move |node| node.host(probe))`. `Probe` is
  `Clone`; clones share one record, kept in memory next to the test (not in the store), so it is read without `await`
  and without naming an instance.
- Its state is `serde_json::Value`, never written: any initial state decodes, so a test keeps the real actor's
  `create` calls (`test.create(&Pricing, &NoState {}).await`).
- `probe.received()` returns `Vec<Received<R::Message>>`: one entry per message, in order of first arrival, with
  public fields `message` (decoded as the ref's family), `from` (`None` for a send from outside an actor), `to` (the
  probe instance) and `correlation_id`. A message handled again because its turn did not commit (a failed turn under a
  retry policy, a lost claim) keeps its one entry.
- `Probe::new()` only records. `Probe::replying(|r: &Received<M>| -> Option<ProbeReply>)` answers: `None` sends
  nothing; `ProbeReply::to_sender(&value)` goes to the message's sender; `ProbeReply::to(address, &value)` to an
  address, such as one the message carries (the `to` of a `ReplyRoute::Actor`). The value is any message family
  (`#[serde(tag = "type")]`). The reply carries the request's correlation id unless `.correlation_id(id)` sets one (the
  `correlation` of a `ReplyRoute::Actor`). It is sent in the probe's turn and committed with it.
- A reply that cannot be sent fails the probe's turn with an ordinary `HandlerError` naming the cause, seen in
  `test.failures()` or the message's outcome; the message stays recorded: `to_sender` for a message without a sender
  (`the message has no sender`), a value that is not a message family (`cannot be encoded`), or an address whose type
  is not registered or does not accept the value's type (`refused`). A reply to an absent instance of a registered type
  fails the turn at commit, as any send does.
- A message that cannot be decoded as the ref's family never reaches the probe (it ends `failed` before any handler
  runs), so `received()` does not show it.
- `examples/tests/reply.rs` no longer has `FixedPricing` and `RejectingPricing`: `fixed_pricing()` and
  `rejecting_pricing()` build probes, and the tests assert what pricing received.

Proof: `crates/cicada-test/tests/probe.rs` (arrival order with two senders and one outside send, any initial state,
no reply, a message handled twice, a reply to the sender and to an address from the message, the three error paths);
the cart tests in `examples/tests/reply.rs`; the rustdoc example of `Probe`.

## 1. Probes in the testing section

**Where.** `docs/guide/core.md`, `Testing with TestActors`: a subsection `Probes` before `Contract snapshots`.

**Text.** To test one actor without its real neighbours, host a `Probe` of the neighbour's ref in its place. It
records each message it receives and can answer with a reply chosen by a closure. Read what arrived with
`probe.received()`, in arrival order, each entry with the decoded `message`, its `from`, the instance `to` and the
`correlation_id`. A Rust block can follow `the_cart_prices_lines_with_a_fixed_pricing_fake` in
`examples/tests/reply.rs`:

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

Then the reply rules: `to_sender` or `to(address, ..)`, the request's correlation id unless `.correlation_id(id)`,
and a reply that cannot be sent fails the turn with the cause named.

**Caveats.** A probe answers with replies only; a refusal in a protocol is an ordinary reply (`QuoteRejected`). For a
neighbour whose turn fails, times out or panics, write a hand-written fake. A probe's contract hash differs from the
real type's (another state schema): use it in a test store only. A message that cannot be decoded as the ref's family
never reaches the probe and is not in `received()`. The record lives in the test's memory, not in the store, so it is
not part of the actor's state.

## 2. Ports and fakes

**Where.** `docs/guide/design.md`, `Ports and fakes`, the paragraph that starts "A fake is another `impl Actor`".

**Text.** `FixedPricing` and `RejectingPricing` are gone. Proposed: "In tests, host a `Probe` of the port's ref in
place of the real actor: the cart tests (the existing link to `examples/tests/reply.rs`) host the real cart with a
pricing probe that answers with a fixed quote or a rejection, then check the cart's state and what pricing received. A fake that must
fail, time out or be slow is still another `impl Actor` with the same `Ref`; choose the implementation with
`App::host`, or in tests through `TestActors::builder().with(...)`." Keep the sentence on `ContainerRuntime` and its
`FakeRuntime`.

**Caveats.** As in item 1.

## Blocking

None. No doctest, link, guarantee row or skill route needs new prose; `docs/guide/design.md` names
`FixedPricing` and `RejectingPricing` as plain code spans, which no check reads.

## Status

All text above is proposed; nothing is prepared by the owner yet. Checks run on the branch: `cargo fmt --all
--check`; `cargo clippy -p cicada-test -p cicada-examples --all-targets --all-features -- -D warnings`; `cargo test -p
cicada-test --all-features` (57 passed); `cargo test -p cicada-examples --all-features` (233 passed, `--test docs`
and `--test skill` included); `openspec validate test-probe --strict`.

## From code review 1

- A reply is also refused when it breaks the message limits (payload too large, a bad correlation id); that error
  says "refused", like a refused address.
- A reply whose type the target takes but whose fields do not fit still commits; the target's turn then fails to
  decode it. Any raw send behaves this way: worth one sentence in the "Probes" section.

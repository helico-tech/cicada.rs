# K07 — A send that was dropped is an error

Source: the design of K01, 2026-12-24. This task needs a design first. It comes after K01.

## Problem

`system.send(&counter, msg).await?` returns `Ok(SendResult::NoSuchInstance)` when the actor does not exist, and
`Ok(NoSuchType)` or `Ok(InvalidPayload { .. })` for the other refusals (`crates/cicada/src/runtime/results.rs`,
`SendResult`). The line compiles without a warning, looks finished and did nothing. `ActorSystem::send` is alone in this:
`ActorCalls::send` (a node, a client or a worker behind a trait), `ActorClient::send` in Rust and `send` in TypeScript all
give an error, and a send in a turn fails the turn. K01 lets a type create its actor with its first message; a type that
does not opt in keeps the trap.

## Change

The typed sends of `ActorSystem` give their refusals as an error that names the actor and the cure, so that `?` is enough:

```rust
let receipt = system.send(&counter, CounterMsg::Add { amount: 1 }).await?;   // Err: counter/a does not exist: …
```

The design decides:

- the shape: `Result<SendReceipt, …>` as in `ActorCalls` and `ActorClient`, so that the four senders are one to learn;
  or an error for the refusals only, with `Accepted` and `Duplicate` kept as they are;
- how code that expects an absent actor asks for it, without parsing a text;
- what of `create`, `cancel` and the other operations with a result enum has the same trap, and whether they go along;
- whether the raw sends, which the HTTP layer uses, keep `SendResult`.

About 67 places in this repository ignore the result today, nearly all in tests.

## Done when

- [ ] A test: `system.send(..).await?` to an absent actor returns an error whose text names the address and says what to
      do; one each for the unknown type and the payload that does not match.
- [ ] A test: a caller that expects an absent actor matches on a variant, not on a text.
- [ ] `docs/how-to/upgrading.md` has the edit before and after; the changelog marks it **BREAKING**.
- [ ] The guides and examples use `?` and nothing more where they send.

## Check

```sh
cargo test --workspace
cargo test -p cicada-examples --doc
```

## Out of scope

The answers of the HTTP routes.

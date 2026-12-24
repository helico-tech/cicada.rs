# K01 — A send can create its actor

Source: developer-experience review, 2026-12-24. This task needs a design first, and an ADR.

## Problem

A message to an actor that does not exist is dropped: `ActorSystem::send`
(`crates/cicada/src/runtime/system.rs:2193`) returns `Ok(SendResult::NoSuchInstance)`
(`crates/cicada/src/runtime/results.rs:89`). `system.send(&counter, Add { amount: 1 }).await?` looks finished and
did nothing. Inside a turn, a send to an absent instance fails the whole turn at commit. So every caller creates
first, and for most small actors the first state is just the default.

## Change

A type can say that its instances come into being with their first message. As a user writes it (the design fixes
the form):

```rust
impl Actor for CounterActor {
    type Ref = Counter;
    type State = CounterState;                       // Default
    fn create_on_send() -> Option<CounterState> { Some(CounterState::default()) }
    …
}
system.send(&Counter { id: "a".into() }, CounterMsg::Add { amount: 1 }).await?;   // creates "a", then delivers
```

- The create and the first message are one transaction of the store, on every backend.
- It must work when the sender does not host the type: a send from another node, from a turn of another actor, and
  over HTTP. So the first state is known where the type is registered, not only in the host's code.
- A type that does not say so behaves as today.
- The contract hash of a type that does not use this must not change: the fixtures and the workers in other
  languages depend on it.

The design decides where the first state is kept, what a worker over HTTP registers, what an actor that was deleted
does on the next send, and whether `NoSuchInstance` from `send` stays an `Ok`.

This changes what the architecture says about a send to an absent instance: write the ADR, its row, and the text
in `docs/architecture.md`.

## Done when

- [ ] The conformance suite has the case: a send to an absent instance of such a type creates it and delivers the
      message, on memory, SQLite and PostgreSQL.
- [ ] A test: two sends at the same moment create one actor and deliver both messages.
- [ ] A test: a send from inside a turn to such a type commits; to a type without it, the turn fails as today.
- [ ] A test over HTTP: `POST /actors/{type}/{key}/messages` to an absent instance of such a type is accepted.
- [ ] `cargo test -p cicada --test fixtures` passes unchanged.
- [ ] `docs/guide/core.md` shows it in its first example. `docs/openapi.json` is regenerated if it changed.

## Check

```sh
cargo test -p cicada --all-features
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada --all-features conformance
cargo test -p cicada-axum --all-features
cargo test -p cicada --test fixtures
```

## Out of scope

Creating with a state that depends on the message.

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

- [x] The conformance suite has the case: a send to an absent instance of such a type creates it and delivers the
      message, on memory, SQLite and PostgreSQL.
- [x] A test: two sends at the same moment create one actor and deliver both messages.
- [x] A test: a send from inside a turn to such a type commits; to a type without it, the turn fails as today.
- [x] A test over HTTP: `POST /actors/{type}/{key}/messages` to an absent instance of such a type is accepted.
- [x] `cargo test -p cicada --test fixtures` passes unchanged.
- [x] `docs/guide/core.md` shows it in its first example. `docs/openapi.json` is regenerated if it changed.

## Check

```sh
cargo test -p cicada --all-features
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada --all-features conformance
cargo test -p cicada-axum --all-features
cargo test -p cicada --test fixtures
```

## Out of scope

Creating with a state that depends on the message.

## Design

**What a user writes.** One provided method on `Actor`. It takes no `self`, as `contract_of::<A>()` has no value.

```rust
impl Actor for CounterActor {
    type Ref = Counter;
    type State = CounterState;

    fn create_on_send() -> Option<CounterState> {
        Some(CounterState::default())
    }
    async fn handle(&self, turn: &mut Turn<Self>, message: CounterMsg) -> HandlerResult { … }
}

system.send(&counter, CounterMsg::Add { amount: 1 }).await?;    // creates counter/a, then delivers
turn.send(&counter, CounterMsg::Add { amount: 1 })?;            // the same, at the commit of the turn
```

```sh
cargo run -- send counter/a --type Add --payload '{"amount":5}' --wait    # no --create any more
```

The default is `None`: as today. TypeScript gets the same:
`defineActor({ type, state, createOnSend: { total: 0 }, … })`.

**Where the first state is kept: in the contract**, as the field `createOnSend`, written only when there is one.

```json
{ "type": "counter", "state": { … }, "messages": { … }, "createOnSend": { "total": 0 } }
```

- The store already keeps each contract as JSON in `actor_types`, so every sender reaches it and no schema migration is
  needed. `Contract` gets `with_create_on_send(Option<Value>)` and `create_on_send()`.
- It counts in the hash. A type without it keeps its hash. Turning it on, or changing the first state, is a changed
  contract: it needs a higher `VERSION` under `serve`, and nothing under `dev`.
- **HTTP.** `PUT /types/{name}` takes the optional `createOnSend` (absent or `null`: none) and `GET /types` shows it. A
  worker, in Rust or TypeScript, registers it with its schemas. The routes of sends and leases do not change.
- **Checks.** A node does not start when the first state encodes to `null`, breaks the limits of a state, does not
  decode again, or differs between two calls (a clock, a random id). `PUT /types` answers `422 invalid-contract` for the
  first two, and for a value that does not match the state schema.

**The store.** In `enqueue`, after the check of a repeated id, an absent target reads the first state from its type's
row. If there is one, the same transaction inserts the actor and then the message. A send to an existing actor costs
nothing more. On PostgreSQL the insert is `create_and_lock`, which a commit uses already: of two sends at once, the
second waits for the first, finds the actor and only enqueues. In a commit, a send to an actor that is absent, or that
the turn deletes, counts as an independent create in the place where creates are applied: after deletes, before pauses.

**Rules.**

- The new actor is independent: no parent, no pin, no labels. Who wants those creates it explicitly; an explicit create
  first works as today, with its own state.
- **A deleted or stopped actor** comes back with the first state at the next send, as a new life. A repeated message id
  does not do that while its outcome is retained: it is a duplicate. The guide warns: do not use it for an actor that
  ends itself and can still get late messages.
- An operator's retry, single or bulk, is a send, so it creates too. A `Failed` or `Stopped` notification never creates,
  and neither do a pause, a purge or a watch.
- A node that hosts such a type checks the address too, as a create does: one that the ref cannot read is
  `OpError::Invalid` (over HTTP a `400`), so a wrong key does not leave an actor behind.
- **`NoSuchInstance` from `send` stays an `Ok`**, beside `NoSuchType` and `InvalidPayload`, for types without a first
  state. `send` of `ActorCalls` already gives an error for all of them.

**What breaks.** Nothing for code that does not use it, except literals of `api::TypeView` and
`api::RegisterTypeRequest`, which get a field. With it: a node before this version still refuses its own sends to an
absent actor, and an older server refuses the unknown field, so upgrade every node first, then raise `VERSION`.

**Written with it.** ADR 0118; `docs/architecture.md`, `core.md` (the first example), `design.md`, `http.md`; rows for
G2 and S2 in `docs/guarantees.md`; `docs/openapi.json` and from it `typescript/src/wire.gen.ts`. In TypeScript further
only the hash, the option of `defineActor` and their tests.

**Not taken.**

- A column of its own in `actor_types`: a migration, and every reader of a contract would need a second value.
- The first state outside the hash: two nodes could disagree, and the last to start would win in silence.
- `const CREATE_ON_SEND: bool` with `State::default()`: it would need `Default` on every state.
- A state given with the send (`send_or_create`): every sender must know it, also other nodes, turns and `curl`.
- Accepting the message and creating the actor at its first turn: a mailbox without a row has no lock and no due time.
- `NoSuchInstance` as an error of `ActorSystem::send`: it breaks every caller that matches `SendResult`. A
  `#[must_use]` on `SendResult` would warn about `send(..).await?;`, which is the very line this task makes right.

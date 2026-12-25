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

- [x] A test: `system.send(..).await?` to an absent actor returns an error whose text names the address and says what to
      do; one each for the unknown type and the payload that does not match.
- [x] A test: a caller that expects an absent actor matches on a variant, not on a text.
- [x] `docs/how-to/upgrading.md` has the edit before and after; the changelog marks it **BREAKING**.
- [x] The guides and examples use `?` and nothing more where they send.

## Check

```sh
cargo test --workspace
cargo test -p cicada-examples --doc
```

## Out of scope

The answers of the HTTP routes.

## Design

**What a user writes.** The typed calls of `ActorSystem` give what `ActorCalls` gives already: a refusal is an
`ActorApiError`, and `?` is enough.

```rust
system.create(&counter, &CounterState::default()).await?;    // Ok(true): created, Ok(false): it existed
let receipt = system.send(&counter, CounterMsg::Add { amount: 1 }).await?;    // SendReceipt { id, deliver_at, duplicate }
```

```text
no such instance: counter/a does not exist: create it first, or let its type do that with `Actor::create_on_send`
no such type: No registered type matches counter/a: first start a node or a worker that hosts 'counter'
invalid request: counter/a refused the message: Payload of 'Add' cannot be decoded: …: build the sender and the
  host from the same version of the type
```

Code that expects an absent actor matches on the variant:

```rust
match system.send(&run, RunMsg::Refresh).await {
    Ok(_) => sent += 1,
    Err(ActorApiError::NoSuchInstance(_)) => {} // deleted meanwhile
    Err(e) => return Err(e),
}
```

**What changes in `ActorSystem`** (`cicada`):

| Call | Today | New |
| --- | --- | --- |
| `send`, `send_with`, `send_to` | `Result<SendResult, OpError>` | `Result<SendReceipt, ActorApiError>` |
| `create`, `create_with` | `Result<CreateActorResult, OpError>` | `Result<bool, ActorApiError>` |
| `watch` | `Result<WatchResult, OpError>` | `Result<bool, ActorApiError>` |
| `set_watch` (new, for the HTTP layer) | | what `watch` is today |
| `send_message…`, `create_actor…` (raw) | the result enums | as today |

- `create` has the same trap (`Ok(NoSuchType)`, `Ok(InvalidState)`), and so has `watch`: a watcher that does not exist
  is `Ok(NoSuchInstance)`, and about 40 places here ignore that. After this, `ActorSystem` and `ActorCalls` differ only
  in the raw calls. The typed calls run through `ActorCalls`, so there is one mapping and one set of texts.
- `SendResult`, `CreateActorResult`, `WatchResult`, `RetryResult` and `RegisterContractResult` become `#[must_use]`, so
  that a raw call whose answer is dropped is a compiler warning.
- `cancel`, `deliver_now`, `retry_message`, `delete_actor`, `remove_type` and the bulk calls keep their enums: there the
  answer is what an operator asks for, the client gives a value too, and "it was gone already" is often fine.
- `TestActors::create` returns `bool`; it still panics on a refusal. `send` and `send_with` still return the `Message`,
  and `send_raw` still the `SendResult`.

**On the wire and in the store:** nothing. The HTTP routes answer as today, with the texts of today.

**What breaks for users.** All of it at compile time:

- A match on `SendResult::Accepted(m)` of a typed send: use `receipt.id` and `receipt.deliver_at`; for the rest of the
  envelope, `status(&receipt.id)`, or `send_message`. `Duplicate` is `receipt.duplicate`.
- A match on a refusal: `Err(ActorApiError::NoSuchInstance(_))`, `NoSuchType(_)` or `Invalid(_)`. Who must tell an
  unknown message type, a bad payload and a conflict of ids apart uses `send_message`.
- `CreateActorResult::Created` and `Exists(record)` are `true` and `false`; `get_actor` or `create_actor` has the record.
- A function that uses `?` on these calls and returns `OpError` returns `ActorApiError` (which has `From<OpError>`). A
  retry on `OpError::Store(StoreError::Unavailable(_))` matches `ActorApiError::Unavailable(_)`.

And one at run time: a refusal that passed a `?` or `.unwrap()` unseen now stops there. That is the purpose.

**Written with it.** `docs/guide/core.md`, `docs/architecture.md` and `design.md` where they name the old results, the
upgrade guide with before and after, the changelog. No guarantee or wire format changes, so no new ADR: a dated
refinement in ADR 0086, as for `ActorCalls`. The examples (`pinned_process`, `websocket_session`, `node_down`,
`flow_events`, `dead_letters_upgrade`), `placement/member.rs` and `actor_tools.rs` get shorter with it.

**Not taken.**

- An error for the refusals only, with `Accepted` and `Duplicate` kept: a fifth shape to learn for one operation.
- The refusals as new variants of `OpError`: functions that return it would still compile, but there would be two errors
  with the same kinds, and `send_and_wait` and `wait_state` of the same struct already give `ActorApiError`.
- More variants in `ActorApiError` (`UnknownType`, `InvalidPayload`, `IdConflict`): over HTTP they need the problem type
  of each answer, and no caller in this repository tells them apart after a typed send.
- `#[must_use]` alone: a warning and a `match` at each send, where `?` should do.
- A helper such as `try_send` that gives `None` for an absent actor: the variant says it in one line.
- `watch` left as it is, with `#[must_use]`: it is the one call of `ActorCalls` that would then still differ.

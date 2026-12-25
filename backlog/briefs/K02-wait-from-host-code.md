# K02 — Wait for an outcome or a state from host code

Source: developer-experience review, 2026-12-24.

## Problem

Host code that sends a message cannot wait for what happened. `ActorSystem` has `outcome(&MessageId)`
(`crates/cicada/src/runtime/system.rs:1813`), which reads once, and no wait at all. `ActorClient` has
`status(id)` (`crates/cicada-client/src/lib.rs:572`) and `wait_state(r, every, until)` (`lib.rs:339`), which has no
deadline and never returns when the state never fits. Every test and every script writes its own polling loop.

## Change

On `ActorSystem` and on `ActorClient`, with the same names and meaning:

```rust
let outcome = system.send_and_wait(&counter, CounterMsg::Add { amount: 1 }, Duration::from_secs(5)).await?;
let outcome = system.wait_outcome(&message_id, Duration::from_secs(5)).await?;
let total = system.wait_state(&counter, Duration::from_secs(5), |s: CounterState| (s.total >= 5).then_some(s.total)).await?;
```

- Each returns a timeout error of its own when the time runs out, and changes nothing in that case.
- `wait_outcome` on a message whose record was removed at its end says so; it does not wait for ever.
- Polling with a short backoff is enough. They must work on virtual time in tests.
- `ActorClient::wait_state` takes the deadline in place of the bare interval: mark it **BREAKING**.

F01 built the same kind of wait: `FlowHandle::result` (`crates/cicada-actors/src/flow/handle.rs`), with
`ActorApiError::TimedOut` and reads after 50 ms, doubled up to 1 s. Use the same error and the same steps, share the code
if that is simple, and read once more at the deadline: an end just before it must not be reported as a timeout.

## Done when

- [x] Tests with `TestActors` on virtual time: an outcome that is done, one that failed with its reason, and a
      timeout.
- [x] A test: `wait_state` returns when the state fits, and the timeout error when it never does.
- [x] A test: `wait_outcome` for a message sent with `Retention::REMOVE_ON_DONE` returns and does not hang.
- [x] The same three through `ActorClient` against a served node.
- [x] `docs/guide/core.md` and `docs/guide/http.md` show the calls.

## Check

```sh
cargo test -p cicada --all-features
cargo test -p cicada-client --all-features
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs
```

## Out of scope

A request with a reply from host code: an actor answers an actor; from a host, use a flow's `request` or read the
state.

# Docs handoff for client-wait-state

Version: 0.32.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`cicada-client` gets `ActorClient::wait_state`:

```rust
pub async fn wait_state<R: ActorRef, S: DeserializeOwned, T>(
    &self,
    r: &R,
    every: Duration,
    until: impl FnMut(S) -> Option<T>,
) -> ClientResult<Option<T>>
```

- It reads the state of `r` at once, calls `until` with it, and returns `Ok(Some(t))` on the first `Some(t)`; else it
  sleeps `every` (`tokio::time::sleep`) and reads again. `T` may be a `Result` when the check itself can fail.
- `Ok(None)` when the actor does not exist at a read, the first or a later one (someone deleted it). It does not wait
  for an actor to appear.
- Asked again after `every`, with no limit, and the error dropped: a transport error that is not a request-building
  error (connection refused, a body that breaks off), and `408`, `429`, `502`, `503`, `504`. This is the same
  "unavailable" set the turn source and `HttpActorApi` use.
- Returned at once: any other status (`500` included, and a `404` that is not the API's own), a state that does not
  decode as `S` (`ClientError::Body`), an invalid ref, a base URL that is not http or https (`ClientError::Http` whose
  `is_builder()` is true).
- No deadline: the caller wraps the call in `tokio::time::timeout`. The wait only reads, so dropping it leaves nothing
  behind. A wrong host or port is asked again like a node that restarts, so such a wait ends only at that timeout,
  which says only that time ran out; a caller that must say why polls `state` in its own loop.
- An `every` of zero is `ClientError::Invalid`, before any request.

Proved by `wait_state_returns_what_its_closure_gives_once_the_state_gets_there`,
`wait_state_is_none_for_an_actor_that_does_not_exist_or_is_deleted_while_it_waits`,
`wait_state_ends_on_a_state_it_cannot_decode_and_refuses_a_zero_interval` and
`wait_state_asks_again_while_the_node_is_unavailable_and_stops_at_any_other_error` in
`crates/cicada-client/tests/client.rs`.

## 1. Wait for a run to end

**Where.** `docs/guide/http.md`, `The client`, after the placement part (the paragraph that ends "explains stable ids,
waiting work and moving an actor.") and before the paragraph on send retries.
**Text.** A short part, for example:

> From 0.32.0, `ActorClient::wait_state(&r, every, until)` polls an actor's state until `until` returns `Some`: it
> reads at once, then every `every`, and returns what `until` gave. It returns `None` when the actor does not exist at
> a read, for example when someone deleted the run; say what that means for your program. A node that does not answer
> for a while (an I/O failure, `408`, `429`, `502`, `503` or `504`) is asked again after `every`; any other error ends
> the wait. It has no deadline: bound it with `tokio::time::timeout`.

```rust,no_run
use std::time::Duration;
use cicada_actors::{FlowRun, FlowState, FlowStatus};
use cicada_client::ActorClient;

let ended = tokio::time::timeout(
    Duration::from_secs(600),
    client.wait_state(&run, Duration::from_secs(1), |s: FlowState<Input, Output>| {
        (!matches!(s.status, FlowStatus::Running | FlowStatus::Cancelling)).then_some(s)
    }),
)
.await??;   // Err(Elapsed): time ran out; Err(ClientError): the wait failed
let Some(state) = ended else { anyhow::bail!("run {} was deleted", run.key) };
let outcome = state.outcome(&run.address()?);
```

The block is not compiled yet: it needs hidden lines for `client`, `run: FlowRun<F>` and the flow's `Input` and
`Output` (any flow of `examples/` will do). Return the state from the closure and call `outcome` on it afterwards: a
closure that returns `s.outcome(&run)` does not compile, as `outcome` borrows the state the closure drops.

**Caveats.** The design's example waits for `FlowStatus::Done` only; the block above waits for any end (done,
cancelled or failed), as a run that fails would otherwise keep the wait going until the timeout. Pick one. The wait
drops the errors it asks again on: a wrong host or port looks like a slow node and ends only at the timeout. Each read
is a `GET /actors/{path}`, so pick `every` with the server's load in mind.

## Blocking

None. The change is additive: no doctest, link, guarantee row or skill route breaks.

## Status

Ran `cargo test -p cicada-client --all-features` (all passed, 39 in `tests/client.rs`), `cargo test -p cicada-examples
--test docs` (11 passed), `--doc` (67 passed) and `--test skill` (18 passed), and `cargo test --workspace` with
PostgreSQL (4169 passed, 0 failed). Part 1 is proposed text, not compiled; the docs session writes it.

# Design

`ActorClient::wait_state`: poll an actor's state over HTTP until a closure says it is done (owner, J6, 2026-12-08).
Factory's `run` command writes this loop by hand: read, check, sleep, read again, and ask again when the node does not
answer.

## Decisions

1. **Signature**, in `crates/cicada-client/src/lib.rs` next to `state`:

   ```rust
   pub async fn wait_state<R: ActorRef, S: DeserializeOwned, T>(
       &self,
       r: &R,
       every: Duration,
       mut until: impl FnMut(S) -> Option<T>,
   ) -> ClientResult<Option<T>>
   ```

   It reads the state at once, calls `until`, and returns `Ok(Some(t))` on the first `Some(t)`; else it sleeps
   `every` and reads again. `T` may be a `Result` when the check itself can fail. Not taken: a closure that returns
   `Result<Option<T>>` (a second error type in the client's result).
2. **An actor that does not exist ends the wait with `Ok(None)`**, at the first read or a later one, as `state` gives
   `None`. The caller says what that means ("someone deleted the run"). Not taken: polling on until it exists (a typo
   in the address then waits for ever); an error (`None` is not a failed call).
3. **What is asked again: the crate's "unavailable" rule.** A transport error that is not a request-building error,
   and the statuses `408`, `429`, `502`, `503` and `504`, are skipped: the next read comes after `every`, with no limit
   on their number. This is the set `turns.rs` and `actor_api.rs` already treat as unavailable; the three share one
   helper. Every other error ends the wait at once and is returned: a request-building error (such as a base URL that
   is not http or https), another status or API problem (`500` included), a state that does not decode as `S`
   (`Body`), an `Invalid` ref. Not taken: `503` only (a proxy in front of a restarting node answers `502` or `504`,
   and a wait only reads, so asking again is safe); a cap on skipped errors (the caller bounds the whole wait).
4. **No deadline.** The caller wraps the call in `tokio::time::timeout`. The wait only reads, so dropping it at any
   point leaves nothing behind. Not taken: a `deadline` argument (one more parameter for what `timeout` does).
5. **`every` of zero is refused** with `ClientError::Invalid` before the first read: it would read without a pause.
6. **No log line, and skipped errors are dropped.** The client does not log. A wrong host or port is skipped like a
   node that restarts, so the wait ends only at the caller's `tokio::time::timeout`, which says only that time ran
   out. That is enough for a command that waits for a run (asked of Factory's `run`); a caller that must say why
   polls with `state` in its own loop. Not taken: a `tracing` warning (a new dependency for one line); returning the
   last skipped error (there is no point at which the wait gives up).
7. **Sleeps use `tokio::time::sleep`.** `ClientError::Invalid`'s doc comment adds the zero `every`.

## Tests

In `crates/cicada-client/tests/client.rs`, against the real TCP server and node the other client tests use, in real
time with an `every` of a few milliseconds:

- a state that reaches the wanted value after two sends returns its `T`;
- a missing actor gives `Ok(None)`; an actor deleted between two reads gives `Ok(None)`;
- a state that does not decode as `S` ends with `Body`; `every` of zero is `Invalid` and sends no request;
- a server that answers `503`, then breaks the response body of the next read (as `lose_first_ack` does), then gives
  the state, returns the closure's value; a server that answers `500` ends the wait with that error after one read.

## Docs

Additive: no doctest, link, guarantee row or skill route breaks. No ADR. The handoff asks for a short part in the HTTP
guide (`docs/guide/http.md`, the typed client): waiting for a run to end with `wait_state`, bounded by
`tokio::time::timeout`, and what `None` means. Its example returns the ended state from the closure (`(s.status ==
FlowStatus::Done).then_some(s)`) and calls `outcome` on that afterwards: a closure that returns `s.outcome(&run)`
does not compile, as `outcome` borrows the state the closure drops. No E2E class uses the new call; the batch gate runs the
suite.

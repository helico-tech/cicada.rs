# F06 — Steps with less ceremony: any error type, a retry per step, policies without `Result`

Source: developer-experience review, 2026-12-24. This task needs a design first. It adds its part to the ADR of F03.

## Problem

- `Step::run` takes `C: FnOnce(String) -> Fut` with `Fut: Future<Output = Result<T, HandlerError>>`
  (`crates/cicada-actors/src/flow.rs:1908`). Every call of a real service ends in
  `.map_err(HandlerError::new)`.
- One retry policy covers every step of a flow: `Flow::retry()` (`flow.rs:111`), by default 7 attempts from 1 s to
  32 s (`crates/cicada-actors/src/supervisor.rs:293`). A charge that must be tried twice and a webhook that may be
  tried for an hour cannot differ.
- Building a policy is three fallible calls: `RetryPolicy::new(max_attempts, backoff) -> Result`
  (`crates/cicada/src/retry.rs:66`), `Backoff::exponential(..) -> Result` (`:191`), `Backoff::fixed(..) -> Result`
  (`:208`).

## Change

As a user writes it (the design fixes the names):

```rust
let receipt = step.run("charge", |key| payments.charge(order, key)).await?;      // any error type
let hook = step
    .run_with("webhook", StepOptions::new().retry(RetryPolicy::fixed(3, Duration::from_secs(5))), |key| notify(key))
    .await?;
```

- A step's closure may return `Result<T, E>` for any `E` that is an error or can be shown as text. The design
  decides how a step says that its error is permanent.
- A step can carry its own retry policy. Without one it uses the flow's.
- `RetryPolicy::fixed(attempts, delay)`, `RetryPolicy::exponential(attempts, first, max)` and `RetryPolicy::none()`
  return a policy, not a `Result`. The design decides what out-of-range values do and says it in the doc. The
  fallible constructors stay.
- With F03: a step's own retries are used up before its error reaches the flow's code.
- From F03: a step's error with context must still end the run at once. F03 finds it along the `source()` chain, but
  `HandlerError` (`crates/cicada/src/turn.rs:37`) has no `context` method and is no `std::error::Error`, so a flow has
  to write an error type of its own for it. Give `HandlerError` a way to add text that keeps the error inside and its
  permanence: `step.run(…).await.map_err(|e| e.context("charging order 7"))?`.

## Done when

- [ ] A test: a closure that returns `Result<T, std::io::Error>` compiles as a step, and its error's text is the
      failure's reason.
- [ ] A test on virtual time: a step with `fixed(3, 5 s)` is tried three times, five seconds apart, while the
      flow's own policy would have tried seven times.
- [ ] A test: a permanent error is not tried again.
- [ ] Tests of the three constructors, the edges included.
- [ ] The flow examples in `docs/guide/actors.md` and in `examples/` lose their `map_err`; one shows a policy per
      step.

## Check

```sh
cargo test -p cicada --all-features retry
cargo test -p cicada-actors --all-features flow
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs
```

## Out of scope

A default retry policy for plain actors: K03.

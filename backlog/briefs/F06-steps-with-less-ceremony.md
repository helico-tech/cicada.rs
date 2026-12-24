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

- [x] A test: a closure that returns `Result<T, std::io::Error>` compiles as a step, and its error's text is the
      failure's reason.
- [x] A test on virtual time: a step with `fixed(3, 5 s)` is tried three times, five seconds apart, while the
      flow's own policy would have tried seven times.
- [x] A test: a permanent error is not tried again.
- [x] Tests of the three constructors, the edges included.
- [x] The flow examples in `docs/guide/actors.md` and in `examples/` lose their `map_err`; one shows a policy per
      step.
      One stays, in `examples/src/flow_runs.rs`: it makes the error of its call permanent, which a plain error cannot be.

## Check

```sh
cargo test -p cicada --all-features retry
cargo test -p cicada-actors --all-features flow
cargo test -p cicada-actors --all-features --test flow_steps --test flow_step_log
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs
```

## Out of scope

A default retry policy for plain actors: K03.

## Design

**What a user writes.**

```rust
// any error type: io, reqwest, anyhow, one of your own, or plain text
let receipt = step.run("charge", |key| payments.charge(order, key)).await
    .map_err(|e| e.context("charging order 7"))?;                      // still ends the run at once
// a policy of its own
let hook = StepOptions::new().retry(RetryPolicy::fixed(3, Duration::from_secs(5)));
step.run_with("webhook", hook, |key| notify(key)).await?;
// a permanent error: say so with a `HandlerError`, as before
step.run("ship", |key| async move {
    match ship(&key).await {
        Err(e) if e.is_refused() => Err(HandlerError::permanent_from(e)),
        other => Ok(other?),
    }
}).await?;
```

**Any error.** The closures of `run`, `all` and `both` return `Result<T, E>` with `E: StepFailure<_>`, a small public
trait of `cicada-actors`: every `std::error::Error`, `HandlerError`, `anyhow::Error`, `String`, `&'static str` and
`Box<dyn Error + Send + Sync>`. The causes stay in the reason (`error sending request: connection refused`). Only a
`HandlerError` can be permanent; all others are retried. A type of your own that only has `Display` needs one line,
`impl std::error::Error for MyError {}`, and the compiler says so.

**The price, agreed.** Rust then has to know `E`. A closure that names no error type stops
compiling (E0283, "type annotations needed"); tried in a prototype:

| Closure | Now | Then |
| --- | --- | --- |
| `\|key\| charge(order, key)`, `async move { charge(&key).await }` | only for a `HandlerError` | any error |
| `async move { Ok(charge(&key).await?) }` | compiles | drop `Ok(…?)`, as in the row above |
| several `?`, then `Ok(value)` | compiles | `Ok::<_, HandlerError>(value)`, or `anyhow::Ok(value)` |
| `async { Ok(()) }` | compiles | `Ok::<_, HandlerError>(())` |

About 50 closures in this repository change (a text search), most of them to something shorter. I recommend it: it is what the brief
shows, and the usual step is one call. The other way is to leave `run` as it is and add a second method for any error;
nothing breaks, but there are two names to choose from, and twice the variants of `all` and `both`.

**A retry per step.** `StepOptions { retry: Option<RetryPolicy> }` with `new()` and `retry(policy)`, like `SendOptions`.
`run_with`, `all_with` and `both_with` take it after the id; the short forms call them with the default. In a parallel
step each call has the policy's attempts for itself.

- The armed `Continue` has the flow's policy, and it was sent before the step was known. So a step with its own policy
  that fails with an attempt left does not fail the turn. The turn commits, counts the attempt in `FlowState::tries`,
  sets `rerun` and arms the next `Continue` after the policy's pause. F05 does this already for a half-saved `all`.
- Nothing new is on the wire. `tries` now counts for any unfinished step; its description in the contract changes, with
  `FLOW_VERSION` still 3. The policy is not saved: the code decides at each attempt, so a deploy can change it.
- Such a failure is a warning in the log, with the step, the pause and the reason. It is not in the message's `failures`
  and `lastError`, as the turn went well.
- Its last error is saved as `stepFailed` and only then reaches the flow's code. A public `Continue` resets the count.
- The policy covers the errors that a closure returns. After a panic, a turn past its maximum or a dead node, the flow's
  policy tries the turn again, as today, also for `none()`: "at most once" still needs the key. A panic or a timeout
  does count as an attempt.

**Policies without `Result`.** `RetryPolicy::fixed(attempts, delay)`, `exponential(attempts, first, max)` with factor 2,
and `none()`, one attempt. A value out of range becomes the nearest allowed one, and the doc says so: attempts 1 to 100,
a delay of zero is 1 ms, a delay over `MAX_DELAY` is `MAX_DELAY`, a `max` below `first` is `first`. A panic instead would
hit inside `Flow::retry()`, in a turn, and stop the run. `new` and the constructors of `Backoff` still refuse.

**Context.** `HandlerError::context(self, text)` keeps the error as the cause, and its permanence. `reason()` of a
permanent error prints only its top message today, so the context would hide "card declined". It now prints the causes,
as for an ordinary error: `charging order 7: card declined`.

**What breaks for users.** The closures in the table. The reason of `HandlerError::permanent_from(e)` gains the causes of
`e`, for every actor. A turbofish on `run`, `all` or `both` needs more parameters.

**Tests.** The lines of Done when; each accepted error type; a permanent error under `run_with`; a parallel step with its
own policy; `none()`; a panic that counts; a context that ends the run at once, permanent and not.

**Not taken.**

- `E: Display`: takes everything, but loses the causes, so a failed request says only "error sending request".
- `E: Into<HandlerError>`: no `anyhow::Error` and no `String`; Rust's coherence forbids those two conversions.
- `StepOptions::permanent_if(|e| …)`: a second way to say what `HandlerError::permanent_from` says.
- `step.retry(policy).run(…)`: also fits `sleep` and `wait`, where it would mean nothing.
- An error with its own retry delay, which the core obeys: keeps `lastError`, but changes the lease routes and every
  worker, for the flows alone.
- Constructors that panic, or `const` ones that fail to compile: a policy often comes from settings.

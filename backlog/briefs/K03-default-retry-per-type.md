# K03 — A type's default retry policy

Source: developer-experience review, 2026-12-24. This task needs a design first.

## Problem

A message is tried once unless its sender gave it a policy: `SendOptions.retry` is `None` by default, and "a failed
handler run of it ends it `failed`" (`crates/cicada/src/turn.rs:207`, set with `SendOptions::retry`, `:245`). The
`Actor` trait has no place to say otherwise (`crates/cicada/src/actor.rs:76-104`). So the one who knows whether a
handler is safe to run again, its author, cannot say it, and every sender has to.

## Change

As a user writes it (the design fixes the form):

```rust
impl Actor for MailerActor {
    fn retry() -> Option<RetryPolicy> { Some(RetryPolicy::exponential(5, secs(1), secs(60))) }
    …
}
```

- It applies to a message that carries no policy of its own. A sender's policy wins.
- It must hold for a type hosted by a worker over HTTP too, in any language. Find out where a retry is decided for a
  leased turn (`docs/worker-rules.md`, `crates/cicada/src/api/leases`) and design for that.
- The contract hash of a type that does not use it must not change.

## Done when

- [x] A test on virtual time: a message without a policy to such a type is tried as the type says, then fails.
- [x] A test: a message with its own policy follows its own.
- [x] A test: a type without a default behaves as today.
- [x] A test with a worker over HTTP hosting such a type.
- [x] `cargo test -p cicada --test fixtures` passes unchanged, or the design says why a fixture changes and the
      worker rules are updated with it.
- [x] `docs/guide/core.md` says where to put a retry policy, with this first.

## Check

```sh
cargo test -p cicada --all-features
cargo test -p cicada-conformance --test app_worker
cargo test -p cicada --test fixtures
```

## Out of scope

Policies per message type within one actor.

## Design

**What a user writes.** One provided method on `Actor`, in the form that `Flow::retry()` has already:

```rust
impl Actor for MailerActor {
    type Ref = Mailer;
    type State = MailerState;

    /// Sending is safe to repeat: the mail service knows the message id.
    fn retry() -> RetryPolicy {
        RetryPolicy::exponential(5, Duration::from_secs(1), Duration::from_secs(60))
    }
    async fn handle(&self, turn: &mut Turn<Self>, message: MailerMsg) -> HandlerResult { … }
}

system.send(&mailer, MailerMsg::Welcome { to }).await?;                          // up to 5 runs: the type's policy
let once = SendOptions::new().retry(RetryPolicy::none());
system.send_with(&mailer, MailerMsg::Welcome { to }, once).await?;               // 1 run: the sender's policy wins
```

The default is `RetryPolicy::none()`: one run, as today. The brief has an `Option`; without it there is one way to say
"no retry" instead of two. In TypeScript, with the `RetryPolicy` that a send takes:
`defineActor({ type, state, messages, retry: { maxAttempts: 5, backoff: { … } }, handle })`.

**Where it is decided.** At the failure of a run, by the code that ran it: the message's own policy, else the type's.
Nothing is stored and nothing is registered.

- On a node, the executor hands the type's policy to the decision beside `message.retry`.
- For a leased turn the server decides, and it may not know the type. The worker therefore sends the policy with the
  failure. `TurnFailure` and the `failed` report of `POST /leases/complete` get one optional field:

```json
{ "kind": "failed", "cause": "handler", "retryable": true, "reason": "smtp: timeout",
  "defaultRetry": { "maxAttempts": 5, "backoff": { "kind": "exponential", "initial": "PT1S", "factor": 2.0, "max": "PT1M" } } }
```

  The server reads the message as it does today and uses `message.retry`, else `defaultRetry`. A worker sends the field
  only with a retryable failure and only when the policy has more than one attempt. With `"retryable": false` the server
  ignores it. A worker that never sends it, in any language, stays correct: W1–W12 and the referee do not change.

**Rules.**

- The contract, its hash, `VERSION`, the store and its schema do not change, also for a type that uses this. So a new
  policy needs no higher `VERSION`, and it holds at once for messages that already wait.
- It covers every message without a policy: sends of host code, turns and HTTP, a `Failed` or `Stopped` notification,
  and the copy of an operator's retry. A stored policy that this version cannot read counts as none, so the type's holds.
- The rest is as with a sender's policy: `failures` counts the runs, a timeout is retried, a permanent failure, an
  undecodable message, a refused commit and the claim limit are not.
- `turn.message().retry`, and `retry` over HTTP, stay what the sender gave. They are `null` for a message that follows
  its type; `failures`, `lastError` and `deliverAt` show the retry. The doc comments say so.
- Flows do not change: `Flow::retry()` keeps its meaning, and a message to a run without a policy is tried once.

**What breaks.** Code that builds or takes apart a `TurnFailure` (an own `TurnSource`, a test) gets the field
`default_retry`, and `TurnFailure` is no longer `Eq`, only `PartialEq`, as a policy holds a float. A type that uses the
default needs its **servers upgraded before its workers**: an older server refuses the unknown field, and the turn is
given up until its lease runs out. An older worker with a newer server behaves as today.

**Written with it.** ADR 0119 (0118 is taken by K01), which amends 0038 and G6: a failed run is repeated only when the
message's policy, or without one its type's, asks for it. `docs/architecture.md`, `docs/guarantees.md` with the new
tests, `core.md` (Retry starts with the type's policy), `http.md`, `typescript.md`, the upgrade guide, the changelog,
`docs/openapi.json` and from it `typescript/src/wire.gen.ts`. TypeScript is not in the task's `touches`, but the wire
types change there anyway; the rest is the option, the field in the report and its tests. The fixtures stay as they are.

**Not taken.**

- In the contract, as K01 does with the first state: it counts in the hash, so a new delay would need a higher
  `VERSION` under `serve`, and all nodes would have to agree. In the contract but outside the hash: two nodes could
  disagree and the last to start would win in silence. For it: `GET /types` could show the policy.
- Written on the message at its send: the sender does not know the type's policy without a read of the registry, and a
  message that already waits would keep the old one.
- `fn retry(&self)`, with a policy from the host's settings: `Flow::retry()` and the brief have no `self`.
- A `const` like `MAX_TURN`: the constructors of a policy are not `const`.
- A field of its own on `TurnReport::Failed` instead of on `TurnFailure`: every match on it would break, not only the
  few places that build one.
- A new case in `fixtures/leases.json`: every port would fail it for a field that it need not send.

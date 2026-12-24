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

- [ ] A test on virtual time: a message without a policy to such a type is tried as the type says, then fails.
- [ ] A test: a message with its own policy follows its own.
- [ ] A test: a type without a default behaves as today.
- [ ] A test with a worker over HTTP hosting such a type.
- [ ] `cargo test -p cicada --test fixtures` passes unchanged, or the design says why a fixture changes and the
      worker rules are updated with it.
- [ ] `docs/guide/core.md` says where to put a retry policy, with this first.

## Check

```sh
cargo test -p cicada --all-features
cargo test -p cicada-conformance --test app_worker
cargo test -p cicada --test fixtures
```

## Out of scope

Policies per message type within one actor.

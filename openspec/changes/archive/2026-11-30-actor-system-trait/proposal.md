# Proposal

## Why

`App::on_start` hooks and `App::task` tasks take an `ActorSystem`, and only a node on the store has one, so
`worker --server` refuses them (ADR 0042, ADR 0064). Factory wants VM workers that reach a node over HTTPS without
database access to run the same start-up code (2026-11-29, relayed on the owner's request). The owner's direction: one
API, two implementations. This first change makes the API a trait with the store's implementation; `http-actor-system`
adds the one over HTTP.

## What Changes

- **BREAKING:** an `ActorSystem` trait (or a trait next to today's struct) with the calls start-up code needs; the
  store node implements it. `App` hooks and tasks take the trait instead of the struct.

To decide in the design: the trait's name and shape (async methods, generic or `dyn`, object safety); which calls it
has (Factory's first scope: `hosted_types()`, `create`, `send`, `watch(WatchTarget::Every, …)`), and what stays on the
store node only; how typed calls (`ActorRef`, `MessageFamily`) look on a trait object; ADR 0042 and 0064's text.

## Out of scope

- The HTTP implementation (`http-actor-system`) and auth (`server-token-scopes`).

## Order

After `container-start-reply-route`. Before `server-token-scopes`.

## Impact

Crates: cicada, cicada-app, cicada-sample-service.

`crates/cicada/src/runtime/system.rs`, `cicada-app`'s hooks and tasks, the guides' doctests that take an
`ActorSystem` (fixes by the docs session).

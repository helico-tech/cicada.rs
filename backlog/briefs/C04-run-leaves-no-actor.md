# C04 — `containers.run` leaves no actor behind

Source: the design of C02, 2026-12-24. It comes after C02.

## Problem

`Containers::run` (`crates/cicada-containers/src/calls.rs`) makes an actor under a random key, waits for the container's
end and returns it. The actor stays in the store with its end and its log, and nobody knows its key: a host that runs a
container per request fills its store. It cannot delete the actor, because `ActorCalls`
(`crates/cicada/src/runtime/actor_api.rs:98`) has create, send, watch and read, but no delete. `ActorSystem` and
`ActorClient` both have one (`crates/cicada/src/runtime/system.rs:1508`, `crates/cicada-client/src/lib.rs:369`).

## Change

1. `ActorCalls::delete_actor(&self, address) -> Result<bool, ActorApiError>`: whether there was one. In `ActorSystem`,
   `ActorClient` and `HttpActorApi`, plus a typed `delete(&r)` beside `create` and `send`. The trait is not released yet,
   so a required method breaks nobody.
2. `Containers::run` deletes its actor after it read the end, once the container is removed. When the container stays
   (Docker gave errors to the end, or `remove_on_end` is off), it keeps the actor, which is what knows the container, and
   logs a warning with its address. A delete that fails is a warning too, not an error of the call.
3. `run_as` keeps its actor, as that makes it safe to repeat. The guide shows the delete for a host that is done with it.

## Done when

- [x] A test: after `containers.run` the store has no actor and `FakeRuntime` no container.
- [x] A test: Docker cannot remove the container; the call returns the end, the actor stays, and a warning names it.
- [x] A test of `delete_actor` on each implementation, over HTTP too, with an actor that is not there.
- [x] A refused delete (a token that may not delete) is a warning; the call still returns the end.
- [x] `docs/guide/containers.md`, the doc of `ActorCalls` and the changelog say it.

## Check

```sh
cargo test -p cicada -p cicada-client -p cicada-containers --all-features
cargo test -p cicada-examples --doc
```

## Out of scope

Removing old actors of `run_as` by age.

# Proposal

## Why

Factory's `browser.check` gets a network name from a caller and must refuse it unless it is an existing, internal,
isolated network of the same work. In 0.26.0 the only call that reveals a network's flags is `ensure_network`, which
creates a missing network, without the caller's labels, so no sweep removes it: a stale name or a typo leaks a network
for good, and Docker has room for about 30 bridge networks. Factory works around it by creating with a probe label and
sweeping that label. Factory asked for a read on 2026-11-29 (its story 0013/01 review).

## What Changes

- `ContainerRuntime` gains a call that reads a network without creating anything, for example
  `inspect_network(name) -> Option<NetworkInfo>`, with at least `internal`, `isolated` and `labels`. A missing network
  is `None`, not an error.
- `DockerRuntime` reads it with Docker's network inspect (the network named exactly `name`, as `ensure_network` already
  matches it; `isolated` read as `ensure_network` reads it). `FakeRuntime` gets the same.

To decide in the design: the name and the shape of `NetworkInfo` (`#[non_exhaustive]`); the trait method's default for
a host's own runtime written before it (`Unsupported`, as for the other later calls).

## Out of scope

- Listing networks, and changing `ensure_network`.

## Order

After `container-secret-files`. Before `topic-delivery-retry`.

## Impact

Crates: cicada-containers.

`crates/cicada-containers/src/runtime.rs`, `src/docker/` (its pure mapping in `map.rs`), `src/fake.rs`, and an E2E
check. Docs handoff: the containers guide's network section.

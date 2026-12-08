# Docs handoff for rustdoc-touchups

Version: 0.33.1. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

None for the handwritten docs: rustdoc only, with no change to behaviour, errors, messages or the public API. The
rustdoc of `ActorSystem::get_actor` now names the fields of the `ActorSnapshot` it returns, `last_turn_at` included,
and says that an absent instance is `None`. The rustdoc of `Cleanup::give_back`
(`crates/cicada-actors/src/flow/pools.rs`) and the doc comment of the test flow `Oversee`
(`crates/cicada-actors/tests/flow_request.rs`) are rewrapped with the same words. Two redundant explicit link targets in
the rustdoc of `Sends` in `crates/cicada/src/observer.rs` are dropped (`cargo doc -p cicada --no-deps` warned about
them), and that paragraph is rewrapped. No guide, README or guarantee row needs new prose.

## Blocking

None.

## Status

`cargo doc -p cicada --no-deps`: no warnings. `cargo test -p cicada-examples --test docs` and the finishing checks are
listed in the builder's report. No prose is proposed or pending.

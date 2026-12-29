# R02 — Keep stored names and prefixes together

## Problem

`cicada-server/src/outputs.rs` repeats the case rule and 64-character cutoff of `cicada-containers/src/outputs/mod.rs`. If these diverge, cleanup can miss the outputs of a run whose container name is not known yet.

## Change

Let the output store module own stored prefixes. Keep the choice of what to spare in the server (ADR 0148).

## Design

Share one normalization step between `stored_name` and a documentation-hidden prefix helper exported by `cicada-containers` for the server. Only a full name gets the suffix derived from the entire original name. Use the helper at startup and when active runs have unknown containers. A matching prefix can protect unrelated outputs; it proves no ownership.

## Done when

- [ ] Inspect the server: no `MAX_STORED_PREFIX`, repeated normalization or inference from a suffix. Both cleanup paths use the shared rule.
- [ ] Test that full stored names start with the stored prefix for mixed case and lengths 63, 64 and 65. Distinct names with a common first 64 characters stay distinct but both are spared by that prefix.
- [ ] Existing folder and object naming tests and server tests of startup, incomplete lists and active runs pass without changing stored names or retention policy.

## Check

```sh
cargo test -p cicada-containers --all-features
cargo test -p cicada-server
```

## Out of scope

No migration, new supported consumer interface, change to `OutputStore`, new retention module or change to download paths.

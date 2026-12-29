# R02 — Keep stored names and prefixes together

## Problem

`cicada-server/src/outputs.rs` repeats the case rule and 64-character cutoff of `cicada-containers/src/outputs/mod.rs`. If these diverge, cleanup can miss the outputs of a run whose container name is not known yet.

## Change

Let the output store module own stored prefixes. Keep the choice of what to spare in the server (ADR 0148).

## Design

Share one normalization step between `stored_name` and a documentation-hidden prefix helper exported by `cicada-containers` for the server. Only a full name gets the suffix derived from the entire original name. Use the helper at startup and when active runs have unknown containers. A matching prefix can protect unrelated outputs; it proves no ownership.

### What a host sees

A host still uses `stored_name` for a known container. Even on a file system that ignores case, `Job` and `job`
have different folders:

```rust
use cicada_containers::{FolderOutputStore, stored_name};

let store = FolderOutputStore::new("/srv/outputs");
assert_eq!(stored_name("Job"), "job-ad617a0fdd57e3f4");
assert_eq!(stored_name("job"), "job-5e8c9902207afaeb");
assert!(store.folder("Job").unwrap().ends_with(stored_name("Job")));
```

Nothing breaks for hosts or operators. No settings, `OutputStore` methods, wire data or download paths change.
Existing folders and object keys stay valid without a migration.

### How the store makes a name

In `cicada-containers/src/outputs/mod.rs`, move the first step of `stored_name` into
`pub fn stored_prefix(prefix: &str) -> String`. Take the first `NAME_PREFIX` characters (64), then lowercase
ASCII letters. Return just that text, without adding a separator or hash. Keep `outputs` private and re-export
`stored_prefix` from `lib.rs` with `#[doc(hidden)]` for the server, not as a supported host API.

`stored_name(container)` starts with `stored_prefix(container)`. It still appends `-` and the first `NAME_HASH`
hex digits (16) of the SHA-256 of the entire original name, including case and characters past the cutoff.
Both stores keep using that name under `containers/`. The check `is_safe_name` stays as it is.

### What the server spares

Import `stored_prefix` beside `stored_name` in `cicada-server/src/outputs.rs`. Remove the local function and
`MAX_STORED_PREFIX`. Keep both calls and the predicates passed to `expire_except`:

- When the startup folder probe fails, `Outputs::prepare` already has the agent prefix in `runs`. Before the
  lists are available, spare every stored name that starts with `stored_prefix(runs)`.
- During regular cleanup, `Running::read` still collects exact stored names, including those it can form from
  generic job keys. Only when an agent container is unknown does it also keep `stored_prefix(&agents::prefix(prefix))`.
  `Running::has` spares exact matches or a match on that optional prefix, for folders and buckets alike.

An incomplete or unreadable list still postpones the whole removal. A worker over HTTP still removes nothing.

### Checks and alternatives

- In the output module, check mixed-case prefixes of 63, 64 and 65 characters against explicit lowercase results
  of 63, 64 and 64 characters. Append a job key and check that each full stored name starts with that result.
- In the server, use a 64-character mixed-case base followed by `agent-1` or `other`. Check that the stored names
  differ but startup cleanup spares both old folders and removes an old folder with a different base.
- Keep the existing layout and active-run tests. Inspect both calls and the incomplete-page return in `all`.

Not chosen:

- Share only the length constant: the two case rules could still drift.
- Strip the suffix off a stored name: the server would have to know the store's layout.
- Move retention into the stores: only the server knows which jobs and runs are active (ADR 0148).

## Done when

- [x] Inspect the server: no `MAX_STORED_PREFIX`, repeated normalization or inference from a suffix. Both cleanup paths use the shared rule.
- [x] Test that full stored names start with the stored prefix for mixed case and lengths 63, 64 and 65. Distinct names with a common first 64 characters stay distinct but both are spared by that prefix.
- [x] Existing folder and object naming tests and server tests of startup, incomplete lists and active runs pass without changing stored names or retention policy.

## Check

```sh
cargo test -p cicada-containers --all-features
cargo test -p cicada-server
```

## Out of scope

No migration, new supported consumer interface, change to `OutputStore`, new retention module or change to download paths.

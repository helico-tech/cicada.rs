Verdict: pass

Reviewer: claude-opus-5-5, same family as the builder (owner: no GPT reviewers since 2026-11-28).

## Blocking findings

None.

## Notes

1. `crates/cicada-containers/src/runtime.rs` (`inspect_network` doc) and `docs-handoff.md` say the errors are `DaemonUnavailable` or `Other`. But the Docker backend maps errors through `map::kind_of`, so a 400 becomes `InvalidSpec` and a 409 becomes `Conflict`. Docker answers a name that matches two networks with a 400 (its ambiguous-results error). The check still fails closed, because every error is a failure. Only the list of error kinds is incomplete. Suggest "and `Other` (or the kind Docker's refusal maps to) for any other failure", or map every non-404 error to `Other` here.
2. `crates/cicada-containers/src/error.rs`: the `ErrorKind::Unsupported` doc lists the trait defaults (`logs_since`, `copy_out`, `make_dirs`, `info`) but not `inspect_network`.
3. The exact-name check also covers odd names. Docker's matching on ids and id prefixes, and a name that changes the URL path or query, all end as `None` unless Docker returns a network named exactly `name`. Good.

## Checked

- All 5 tasks are ticked, and their work is in the diff.
- Every spec scenario has a test:
  - Missing network: the fake test and E2E.
  - Isolated network with a label: the fake test and E2E.
  - Runtime written before the call: `Older` in `fake.rs`.
  - Id prefix: the map test and E2E.
  - Old daemon (API 1.47): the map test.
- Behaviour matches design decisions 1–6:
  - Version rule only in `inspect_network`.
  - `ensure_network` unchanged.
  - The agreed version comes from `client_version()`, as in `ensure_network`.
- No ContainerRuntime wrapper outside test doubles has to forward the new call.
- Rules:
  - Public items have doc comments.
  - CHANGELOG has the Added line under unreleased.
  - Version is 0.27.1 in `Cargo.toml`, both skills and `plugin.json`.
  - No protected docs or generated references changed.
- `docs-handoff.md` matches the code at head: test names, the fake's behaviour, the caveats, Blocking: none, and the status claims no prose was written.

## Not checked

- I ran no build, tests, E2E or clippy. I did not look at the gate evidence (I was told not to run `scripts/gate.py`).
- I did not confirm Docker's 400 for an ambiguous name against a live daemon.

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28

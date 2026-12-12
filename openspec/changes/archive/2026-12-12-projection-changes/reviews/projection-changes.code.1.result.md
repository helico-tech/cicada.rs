Verdict: pass

Reviewer: claude-opus-5-5 (same family as the builder; owner: no GPT, 2026-11-28).

## Blocking findings

None.

## Notes

1. `crates/cicada-client/src/changes.rs`, the rustdoc example of `projection_changes`: the text says to read again
   "after a short pause", but the loop reads `rows` at once on every hint, and `page` is unused. A comment such as
   `// debounce first` would make the example match the text.
2. After a start, a subscriber can get up to three `resync`s in a row: the subscription's own, the first scan's note
   (`served` is `None` before it), and the end of the scan that follows the actor feed's first `Resync`. This is
   harmless and the builder reported part of it. It is worth one clause in the handoff's "debounce" sentence.
3. `crates/cicada/src/runtime/system.rs`: the rustdoc of `scan_projections` still says "without hints". It means the
   actor feed, which now reads ambiguously next to the projection's own hints. "without the actor feed" is clearer.
4. `Work::stop` closes the hub, and `Runner::run` closes it again after `work()` returns. This is harmless; one owner
   would be simpler.

## What I checked

- Tasks 1–4 are ticked and in the diff.
- Every scenario of `specs/projections-http` has a test (core `projection_changes.rs`, the axum and client tests).
- The `served` note, `serving()`, the `Gone`, `None` and `Stale` paths, the failing actors dropped by `retain`, the
  `resync` flag being re-set after a store error, and the hub open/close order in `start`, `stop_with_grace` and
  `TestActors`.
- `serve` stops the node before its drain, so these streams end without waiting for the drain.
- The route has the `operator` scope in `docs/openapi.json`.
- `CHANGELOG.md` has the entries under 0.36.3. Version 0.36.3 is in `Cargo.toml`, both skills and `plugin.json`.
- No protected docs changed; only the generated `openapi.json`.
- The handoff is true to the code: the 1,024 lag, the close at the start of `stop`, the empty `200`.

## What I did not check

- I ran no tests, no build and no E2E (`ClusterApiTest`). I relied on the builder's reported checks.
- I did not confirm by running that `docs/openapi.json` has no drift.
- No gate evidence was looked at.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

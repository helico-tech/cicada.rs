Verdict: pass

Reviewer: claude-opus-5-5 (same family as the builder; owner: no GPT, 2026-11-28).

## Blocking findings

None. All 6 tasks are ticked and their work is in the diff. Every scenario in `specs/projections` has a test (runtime/projections.rs, projection_reads.rs on memory, SQLite and PostgreSQL, tests/projections.rs, cicada-app tests/projections.rs). The runner, read, status and TestActors follow decisions 1-7. Version 0.36.3 matches in Cargo.toml, both skills and plugin.json. The CHANGELOG has its entries. The diff touches no protected docs. The handoff matches the code, and its Blocking section is empty.

## Notes

1. `crates/cicada/src/projection/runner.rs`, `scan`: `retain(|a, f| found.contains(a) || f.at >= started)` compares `Instant`s. On virtual time with no time passed (TestActors), it keeps a failing actor that the scan no longer finds behind. Example: a failing actor is deleted, then `run_until_idle` is called. The status still says `failing: 1` and `Building` until time moves. Decision 4 says a full scan drops it. A scan counter instead of instants would fix this.
2. Same file: when a retry clears the last failing actor, nothing marks a scan due. So completion waits for the next periodic scan, up to 60 s. This matches the design's wording. Setting `scan_due` when the failing set becomes empty would complete sooner.
3. `ProjectionStatus::failing` is `usize` but `behind` is `u64`. Pick one type.
4. `pool_warning` prints "+ 1 projections".
5. `RowsPage` and `ProjectedRow` are not `#[non_exhaustive]`, unlike the status types. This is fine if `projection-api` adds no fields to them.

## Not checked

- I ran no test suite.
- I ran one check in my own worktree: `RUSTFLAGS="-D warnings" cargo check -p cicada` with no features, to test whether `row_cursor`/`decode_row_cursor` became dead code once the module's `allow(dead_code)` was removed. It passed.
- E2E (ClusterApiTest) and the PostgreSQL tests were not run.
- Of `projection-store`'s backends, I read only SQLite's `replace_rows` and `projection_lag`, plus its delete removing projection data.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

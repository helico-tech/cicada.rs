Verdict: ready for tasks

## Blocking findings

None.

## Notes

1. **"Just after" is too narrow** (decision 2; the spec scenario "A completion just after the removal"; ADR 0102 "Not promised"). A scan that was running when the removal committed still completes its version (`app-projections` decision 2). The rows it wrote before the removal stay missing until the next scan. Write "a version completed by a scan that ran across the removal".
2. **A stopped runner never scans again** (`app-projections` decision 2: a higher version was complete). So "SHALL build its version again ... at its next scan" fails for it; it rebuilds only after a restart. Narrow the requirement, or say so in decision 2.
3. **One name.** The store answers `NotFound`, the core `Absent`; `RemoveTypeResult` uses `Absent` in the store too.
4. **Docs not named.** `no-such-projection` will mean "not declared here" on reads and "nothing stored" on the delete. Its rustdoc should give both, as `NO_SUCH_TYPE`'s does (`crates/cicada/src/api/mod.rs`). ADR 0102's HTTP list and the route table in `crates/cicada-axum/src/lib.rs` lack `DELETE /projections/{name}`.
5. **One large transaction.** It deletes every row of every version. On PostgreSQL it runs under the 30 s socket timeout; on SQLite it holds the only writer while it runs. `complete_projection` behaves the same. A removal that times out removes nothing (503). The operations handoff could say so.

## Questions for the owner

None.

## Not checked

- No build or tests run; nothing is built yet.
- Not read: `projection-store`'s worktree, `app-projections`' spec delta in full, `projection-changes`' spec.
- Reviewed at HEAD 7a1c951b, which reopened `projection-store` after this request. The change still holds under the new `replace_rows` rule: after a removal no source row is left, so an older snapshot is written and the scan catches up.

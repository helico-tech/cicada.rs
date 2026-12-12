---
id: app-projections.code.2
kind: code
change: app-projections
round: 2
base: ec08699986970c975af59f6da2c67e7f7200a1f3
head: 3ab1c9109b284b046ddf474df3e14fd0a52ddf25
built-by: claude-opus-5-5
previous: 44feb1046128b080f9251c35eb9713e77ed135c4
requested: 2026-12-12T19:32:26+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done app-projections.code.2 <file>`.

## Note from the requester

Version: 0.36.3

Round 2 (builder claude-opus-5-5), head 3ab1c9109b284b046ddf474df3e14fd0a52ddf25 on main ec086999. Round 1 passed; this
round checks round 1's five notes, taken in code, and the rebase after a CHANGELOG conflict.

Notes (one commit "Count scans instead of comparing times…"): 1 each scan has a number, a failure records the scan
running; a full scan drops a failing actor it did not find unless it failed during that scan (test
a_failing_actor_that_is_deleted_no_longer_holds_back_completion in crates/cicada/tests/projections.rs, Building to
Complete with no time moving); 2 a try outside a scan that fixes the last failing actor asks for a scan, which a scan
clears itself (test a_retry_that_fixes_the_last_failing_actor_completes_the_version_before_the_periodic_scan in
src/tests/runtime/projections.rs, within 30 s while the periodic scan was ~50 s away); 3 ProjectionStatus::failing
u64; 4 "+ 1 projection" singular, unit test; 5 RowsPage and ProjectedRow #[non_exhaustive].

Rebase: only CHANGELOG.md conflicted: one 0.36.3 section; Added: two transcript entries, projection-store,
sandbox-changes, app-projections; Changed: the two cicada-sandbox entries; summary covers all, keeps the bold warning,
drops "Nothing public uses it yet".

Checks after the rebase: fmt; clippy --workspace --all-targets; cargo test -p cicada --all-features with PostgreSQL
2,187; cargo test -p cicada-app 273; cicada-examples --test docs 11, --doc 91.

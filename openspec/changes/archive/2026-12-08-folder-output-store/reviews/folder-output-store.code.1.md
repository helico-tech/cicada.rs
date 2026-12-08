---
id: folder-output-store.code.1
kind: code
change: folder-output-store
round: 1
base: 8bfdb61d8d9d91a272a402926fa54dc61b262386
head: cb17b9e52ceeb2669844cc2ca6e5533c12605bd6
built-by: claude-opus-5-5
requested: 2026-12-08T09:13:22+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done folder-output-store.code.1 <file>`.

## Note from the requester

Version: 0.32.0

Builder report (claude-opus-5-5): all four tasks done. Code in crates/cicada-containers/src/outputs/folder.rs, tests in
outputs/folder/tests.rs, exported from the crate root with no feature. Version raised to 0.32.0 in every version place,
docs/openapi.json regenerated, CHANGELOG.md `## 0.32.0 — unreleased` with an Added entry, docs-handoff.md written.
Checks run, all passed: fmt; clippy workspace -D warnings and cicada-containers all features; cargo check -p
cicada-containers no features; cargo test -p cicada-containers --all-features 387 passed; cargo test --workspace with
PostgreSQL 4177 passed; cicada-examples --test docs; openspec validate --strict. Not run: E2E, gate.
Choices the design left open: a log line counts as a record only if it ends in a newline; every call that reads
files.json checks its hashes, so files and put_file also fail with Other on a damaged index.
The builder wrote the code from design.md alone and did not open the customer's checkout.

---
id: sandbox-door-catalog.code.2
kind: code
change: sandbox-door-catalog
round: 2
base: ec3fc57eda1c84e7b69ca09ee3b5655651927a73
head: fd5e4c36c6b4a4aa6d98b3554f7c9b8607cd7f65
built-by: claude-opus-5-5
previous: a0f60ac3ef3361c3a55c1ae7fc0d9d7beaa8352e
requested: 2026-12-12T22:11:29+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-door-catalog.code.2 <file>`.

## Note from the requester

Version: 0.37.0

Round 2 after round 1's pass with notes; review only the last commit. Builder claude-opus-5-5, head
fd5e4c36c6b4a4aa6d98b3554f7c9b8607cd7f65: one new commit on the three rebased onto main ec3fc57e (main moved only in
openspec/changes/).

Notes taken: 1 doc comments rewrapped at 120 (catalog.rs, container.rs, run.rs, lib.rs). 2 the snapshot
test.agent-container.json recorded again: only the descriptions of ModelPrices and ResolvedLlm.budget changed. 3
`door::decimal` refuses a non-finite value ("is not a number") and a negative one ("is negative") before the size
check, -0.0 still 0; the catalog's `usd` reader calls `decimal` alone, so TOML nan/inf/-inf fail by name; the door's own
check that called a NaN rate "negative" is removed, `DoorFile::check` takes decimal's messages; new tests
a_value_that_is_not_a_number_or_is_negative_is_refused_by_name (sandbox unit) and
a_toml_amount_that_is_not_a_number_or_is_negative_fails_by_name (tests/llm.rs); the rustdoc example shows both; a
changelog line. 4 `SecretError::Name.name` holds the bare name as `Read.name`; Display quotes it; tests/secret.rs checks
it.

Checks after the rebase: fmt; clippy -p cicada-sandbox -p cicada-agents --all-targets --all-features; cargo test -p
cicada-sandbox -p cicada-agents --all-features 286 passed; cargo doc -p cicada-agents -p cicada-sandbox --no-deps with
RUSTDOCFLAGS=-D warnings; cicada-examples --test docs 11.

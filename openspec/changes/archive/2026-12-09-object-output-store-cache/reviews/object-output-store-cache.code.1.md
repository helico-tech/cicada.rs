---
id: object-output-store-cache.code.1
kind: code
change: object-output-store-cache
round: 1
base: 6ba0c95d189babee135fba92386dc89023db42e9
head: 4d3eb4122328b76791cc9abb0c98e33144f4b98f
built-by: claude-opus-5-5
requested: 2026-12-09T20:36:43+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done object-output-store-cache.code.1 <file>`.

## Note from the requester

Version: 0.33.3

Builder report (claude-opus-5-5), head 4d3eb4122328b76791cc9abb0c98e33144f4b98f, 3 commits on main 6ba0c95d. Builds
object-output-store-cache with its grouped sibling object-output-store-expire (ADR 0083).

Tasks 1-5 done: the per-value cache (shared by clones, bound 1024, least recently used evicted) and the remembered
append_logs; the remembered log_end and archiver tests on paused time; with_retention_days and expire(), is_safe_name
moved to outputs/mod.rs, the before hook on Wrapped::list; rustdoc, version 0.33.3 everywhere (openapi.json
regenerated), CHANGELOG entries, docs-handoff.md; finishing checks.

Checks: fmt; clippy -p cicada-containers --all-features -D warnings clean; cargo test -p cicada-containers
--all-features 441 passed; cargo check -p cicada-containers with none and each of testing, docker, objects,
objects-aws, objects-azure alone; cargo test --workspace 4400 passed; cicada-examples --doc 81, --test docs 11;
openspec validate --strict. Not run: PostgreSQL tests (CICADA_PG_URL unset), E2E (Docker busy with the gate).

Departures: a Conflict that a listing finds keeps the end it just learned; every other failure drops the entry
(test a_generation_changed_during_a_remembered_append_lists_and_conflicts).
an_empty_block_folder_and_a_staged_file_on_disk_are_skipped uses a new value, as the page-gone test does. expire
errors start with "expire: outputs of <safe name>: ...".

Docs: handed off, no blockers.

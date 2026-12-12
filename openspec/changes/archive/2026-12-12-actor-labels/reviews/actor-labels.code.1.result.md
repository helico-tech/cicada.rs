Verdict: fix needed

## Blocking

1. `openspec/changes/actor-labels/docs-handoff.md`, sections 5-6: two places that state the schema version are not named, so they go stale with migration 11. `docs/how-to/upgrading.md:6` says "Stores write schema version 10". `docs/operations.md:131-135` has one line per additive schema (0.28.1's schema 9, 0.33.0's schema 10) and gets none for 0.34.0. The actor-last-turn handoff named that operations.md line, with its text. See `git show 893c4d7a:docs/operations.md | sed -n 130,136p`. Fixed: the handoff names both places with text, e.g. "Version 0.34.0's schema 11 only adds `actors.labels` and is additive: start new nodes first, then stop old ones, and do not restart 0.33 nodes against the migrated schema. Children that old nodes create inherit no labels." and "schema version 11".

## Notes

1. `crates/cicada-app/src/cli.rs`, `label`: hardcodes 100. The public `cicada::runtime::limits::MAX_LABEL_VALUE_LENGTH` could be used instead (the pin parser hardcodes its limit the same way).
2. `--label repo=a --label repo=b` silently keeps `b`. Neither the help text nor a test says so.
3. The fuzz comparison now records `labels`, but fuzz creates never carry any, so it only ever compares `{}`.
4. The doc of `ActorSystem::get_actor` (`runtime/system.rs`) lists the snapshot's fields without labels.
5. Spec "A report with labels to an older server" gets no new test. The existing fixture `complete-request-unknown-create-field` (`deny_unknown_fields`) shows how the refusal works, which is enough.

Checked: all tasks are ticked and their work is in the diff. Every other scenario has a test. The merge, the Rejected over 16 and the restart labels are right in memory, SQLite and PostgreSQL (including the in-place UPDATE). Also: the appended migration, doc comments, CHANGELOG, the regenerated openapi.json and cli.md, and version 0.34.0 in Cargo.toml, both skills and plugin.json. No protected docs were edited.

## Not checked

I ran no test, clippy, fmt, gate or E2E. I relied on the builder's report.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

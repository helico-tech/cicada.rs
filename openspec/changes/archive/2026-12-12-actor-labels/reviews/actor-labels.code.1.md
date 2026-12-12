---
id: actor-labels.code.1
kind: code
change: actor-labels
round: 1
base: 47aac157c0cc17bb98631d9f04cbf7a36632fd1f
head: 893c4d7a55c67e4f0a76e3baf730985e7144b0ac
built-by: claude-opus-5-5
requested: 2026-12-12T07:54:08+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done actor-labels.code.1 <file>`.

## Note from the requester

Version: 0.34.0

Builder (claude-opus-5-5) report, head 893c4d7a55c67e4f0a76e3baf730985e7144b0ac on feat/actor-labels:

- Tasks 1-6 done in 5 commits (tasks 1 and 2 share one: the new fields had to reach the store and callers to compile).
- Checks: fmt; clippy -D warnings with and without --all-features; cargo test --workspace with CICADA_PG_URL 4438
  passed; cicada-examples --doc 81, --test docs 11, --test skill 18; --test fixtures 9; cicada-conformance app_worker
  passed; E2E ClusterApiTest 11, SampleExecutorTest 7; openspec validate strict; cicada builds alone per feature.
  Not run: the gate.
- Departures: inside the private Backend trait the required method is now `create_with(.., labels)`; the old `create`
  stays as a test-only default method (about 86 test calls unchanged). `CreateActorRequest` and `ActorCreateView` also
  gain `labels`, so their literals break too (changelog and handoff name them). `cicada create actor --label` repeats
  the label rules in its own parser, as `--pinned-to` does; more than 16 labels is a 400 from the server there, not a
  usage error.
- Docs: handed off, no blockers (openspec/changes/actor-labels/docs-handoff.md).

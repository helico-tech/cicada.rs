Verdict: pass

## Blocking findings

None. Both tasks are ticked and their work is in the diff. `.fuse()` on the `unfold` stream (`docker/mod.rs:561`) fixes the panic, also after the `Unsupported` item, whose next poll already gives `None`. The scenario "Reading an ended follow again" is tested on the fake (`fake.rs:1120`, `Ready(None)`) and on Docker (both `ContainerDockerTest` steps). The version is 0.36.2 in `Cargo.toml`, `Cargo.lock`, both skills, `plugin.json` and `openapi.json`. The CHANGELOG has a `Fixed` entry. No protected docs are touched. The handoff is true.

## Notes

1. `error.rs:35` is 141 columns. rustfmt does not wrap doc comments, so the gate passes. Rewrap it to 120.
2. The `sleep 1` reason (Docker can store a stderr line before the stdout lines just written before it) is something users may want to know. The `follow_logs`/`logs_since` rustdoc promises only "log order". The handoff calls it test-only. If it should not be, it could be a later caveat line in the rustdoc.

## Not checked

I ran no tests or E2E, and no PostgreSQL. I did not check the builder's gate evidence.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

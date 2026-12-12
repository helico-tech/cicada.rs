---
id: container-follow-fixes.code.1
kind: code
change: container-follow-fixes
round: 1
base: 71075f6b5aac64175d9ebc8f63959874f775735c
head: d5c5f862c4a370a8754f6017532495fd21479d4f
built-by: claude-opus-5-5
requested: 2026-12-12T14:41:29+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done container-follow-fixes.code.1 <file>`.

## Note from the requester

Version: 0.36.2

Builder (claude-opus-5-5) report, head d5c5f862c4a370a8754f6017532495fd21479d4f, three commits on 71075f6b.
- Task 1 (02692796): DockerRuntime::follow_logs returns Box::pin(lines.fuse()); rustdoc in runtime.rs (trait),
  error.rs (Conflict, Unsupported), fake.rs (fail_follows); the fake's end test checks Ready(None).
- Task 2 (a335cd80): the two ContainerDockerTest steps read once more after the end; CHANGELOG 0.36.2 unreleased with
  a Fixed entry; version 0.36.2 in Cargo.toml, Cargo.lock, both skills, plugin.json and docs/openapi.json; handoff.
- d5c5f862: the follow step's script has `sleep 1;` before `echo "err 4" >&2`: Docker's two pipes stored err 4 before
  the stdout lines written just before it (4 of 6 runs failed the order check; a plain docker create/start/logs showed
  the same in 2 of 12). Decided in the loop; the full cross-stream order check stays.
Checks: fmt; clippy workspace, cicada-containers all features and cicada-e2e -D warnings; cicada-containers 460;
--test docs 11; --test skill 18; openspec validate --strict; rustdoc -D warnings; ContainerDockerTest 5 of 5 after the
sleep (46 steps). Not run: cargo test --workspace, PostgreSQL.

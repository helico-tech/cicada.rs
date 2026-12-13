---
id: agent-images-trixie.code.1
kind: code
change: agent-images-trixie
round: 1
base: 0e1d257a475a3c125d857aff95eafae967f7951a
head: a21a500726701ec7773ca8746e6ceba7a3461ce1
built-by: claude-opus-5-5
requested: 2026-12-13T14:50:08+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done agent-images-trixie.code.1 <file>`.

## Note from the requester

Version: 0.40.1

Builder's report (Claude opus, effort high), head a21a500726701ec7773ca8746e6ceba7a3461ce1:

- Task 1: `images/agent/Dockerfile` builds `command` on `debian:trixie-slim` and `claude-code` on `node:24-trixie-slim`,
  plain tags. Both images built; git 2.47.3 in each.
- Task 2: new step `a_run_checks_out_of_a_reftable_mirror_on_both_images` in `AgentRunDockerTest`
  (`e2e/tests/suite/agent_run_docker.rs`); a helper `try_git` lets git's stderr reach the panic; a host git without
  `--ref-format=reftable` fails with a message naming git 2.45. The need is in `e2e/README.md`.
- Task 3: 0.40.1 in every version place, `docs/openapi.json` regenerated, CHANGELOG `## 0.40.1 — unreleased`,
  `docs-handoff.md` written.
- Checks: fmt --check pass; clippy -D warnings pass; `--test skill` 18 passed; `--test docs` 11 passed;
  `CICADA_E2E=1 CICADA_E2E_ONLY=AgentRunDockerTest` 14 passed, 0 failed, 128 s, new step included (run before the
  version bump, which changes no behaviour); openspec validate --strict valid.
- Not checked: that the new step fails on bookworm's git 2.39; PostgreSQL tests (no crate using it changed).
- Departures: none. Breaking: none (a host image `FROM` the targets gets trixie's packages). Docs: handed off, no
  blockers (agents guide own-image example to trixie + git 2.45 line; upgrade guide section for 0.40.1).

---
id: agent-image.code.2
kind: code
change: agent-image
round: 2
base: ffe78187d34531e039b6ab641db5ee37563a7de0
head: 498443019ecbbf42d6150912d146724d439422ee
built-by: claude-opus-5-5
previous: 92468d25af33a55d7e6eb8e6e1e381d6f1901595
requested: 2026-12-12T12:23:15+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done agent-image.code.2 <file>`.

## Note from the requester

Version: 0.36.0

Round 2 of agent-image. Head 498443019ecbbf42d6150912d146724d439422ee; round 1's head 92468d25. Review only the fix
commit(s) since round 1.
- Blocking 1: Node::ended in e2e/tests/suite/agent_run_docker.rs waits until the status is neither Running nor
  Cancelling, same 180 s limit.
- Blocking 2: docs-handoff.md's caveat: the Catalog refuses a mount at, in or holding /in, /out, /work or /tmp
  (refused, checked against RUNNER_FOLDERS in catalog.rs); a /out the user cannot write leaves no end.json (failed,
  noEndFile); only a /work the runner cannot make or a failed checkout is failed with the reason badInput.
- Notes: the handoff's own-image Dockerfile installs ca-certificates and git; images/agent/Dockerfile's cache mounts
  have their own ids (cicada-agent-cargo-registry, cicada-agent-target).
Checks: the E2E class 4/4 in 94.8 s (images rebuilt with the new cache ids), no container left; fmt; clippy -p
cicada-e2e -D warnings; --test docs 11.

---
id: container-ulimits.code.1
kind: code
change: container-ulimits
round: 1
base: 0aff3505586af7c48a8de52c121b4c0099ec445d
head: 70660bb12ca593e7264b065073cd3d7b7e7699cc
built-by: claude-opus-5-5
requested: 2026-11-30T17:54:28+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done container-ulimits.code.1 <file>`.

## Note from the requester

Version: 0.29.2

Builder's report (claude-opus-5-5), head 70660bb1 on feat/container-ulimits:
- Tasks 1-5 done: Ulimit + ContainerSpec::ulimits + check_ulimits + Debug; HostConfig.ulimits in name order, none when
  empty; check in DockerRuntime::create and the fake; docs of the fake and ContainerRuntime::create; E2E step in
  ContainerDockerTest; 0.29.2 in every version place, CHANGELOG heading started; handoff.
- Checks: cicada-containers --all-features 375 passed; ContainerDockerTest E2E 42 passed incl. the ulimits step
  (nofile -1/-1 passes create, fails start with Other); clippy containers+e2e all features, and containers with no
  features / docker / testing alone, clean; fmt clean; examples docs 11, skill 18, doc 59; cicada-axum openapi 14
  after rewriting docs/openapi.json (version line only); openspec valid.
- Not run: gate, workspace tests and clippy, PostgreSQL tests. Departures: none.

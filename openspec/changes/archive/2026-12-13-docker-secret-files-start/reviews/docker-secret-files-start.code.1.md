---
id: docker-secret-files-start.code.1
kind: code
change: docker-secret-files-start
round: 1
base: db0e213d2aa642691b99abda07dc79b24460a254
head: a5d8ade747aa7116f179cd2bb5054e28dbbaf007
built-by: claude-opus-5-5
requested: 2026-12-13T03:54:09+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done docker-secret-files-start.code.1 <file>`.

## Note from the requester

Version: 0.37.0. Release: now.

Built by a Claude builder on main db0e213d, head a5d8ade7.

Builder's report, in short:
- Task 1 (8dad1c7d): `start_found` drops the attach after `write_all` and `shutdown()`, with a comment saying why; the
  `DockerRuntime` rustdoc bullet on secret files says the same.
- Task 2 (af023c6c): E2E step `long_running_containers_with_secret_files_start_within_10_seconds` in
  `e2e/tests/suite/container_docker.rs`: nineteen starts with a file, one plain `start`, each bounded at 10 s.
- Task 3 (a5d8ade7): `### Fixed` in 0.37.0 naming 0.28.1 to 0.36.3, a summary sentence, the handoff.
- Checks: `cargo test -p cicada-containers --all-features` 478 passed; fmt, clippy -D warnings, feature-builds.sh,
  openspec validate --strict pass. E2E on OrbStack (Docker 29.4.0): `ContainerDockerTest` before the fix failed 2 of 2
  runs (3 of 20, then 2 of 20 starts past 10 s); after it passed twice (48 of 48); `AgentRunDockerTest` after the fix
  passed in full twice (12 of 12). Not run: workspace-wide tests, the gate.
- The diagnosis with logs and a reproduction program: `/private/tmp/claude-501/s/382925752517/scratchpad/flake/`.
- Docs: handed off, not blocked.

Do not run Docker or the E2E suite.

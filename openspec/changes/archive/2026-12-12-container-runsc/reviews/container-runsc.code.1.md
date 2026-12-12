---
id: container-runsc.code.1
kind: code
change: container-runsc
round: 1
base: 3d684a1a273ebfc735e68957306ef2f8fbdecf36
head: 29958c346b56f0f1fdb3bad8aee78d88ab599881
built-by: claude-opus-5-5
requested: 2026-12-12T13:56:03+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done container-runsc.code.1 <file>`.

## Note from the requester

Version: 0.36.1

Builder (claude-opus-5-5) report, head 29958c346b56f0f1fdb3bad8aee78d88ab599881 on 3d684a1a, three commits.
- Task 1 (cicada-containers): ContainerSpec::runtime and the public check_runtime_name (doctest); the spec's check runs
  it on Docker and on the fake; Docker gets HostConfig.Runtime; Docker answers an unknown runtime with 400, which the
  existing mapping makes InvalidSpec (no new mapping); the field's rustdoc names --overlay2=none.
- Task 2 (cicada-agents): ImageConfig::runtime checked in Catalog::new (refused as images.<name>); ResolvedImage::runtime
  skipped in JSON when None and set on the container's spec; a missing end.json under a runtime adds a hint, naming
  --overlay2=none for runsc; AGENTS_VERSION 1; both contract snapshots recorded again (version 2); the read-only-root
  rustdoc line reworded.
- Task 3: E2E step an_unknown_runtime_fails_create_and_a_malformed_one_makes_nothing; Added entry and a summary
  sentence in CHANGELOG; docs-handoff.md.
Checks: cicada-containers 460; cicada-agents 49; E2E ContainerDockerTest 46; cicada-examples --doc 91, --test docs 11,
--test skill 18; clippy workspace and both crates all features -D warnings; fmt; dependency-trees.sh; openspec
validate --strict. Not run: cargo test --workspace; nothing under gVisor (not installed).
Departures: none.

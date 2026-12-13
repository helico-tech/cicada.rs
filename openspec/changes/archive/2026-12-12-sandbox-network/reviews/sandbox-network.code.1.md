---
id: sandbox-network.code.1
kind: code
change: sandbox-network
round: 1
base: bd7e1df89000024524a944798354e0667984d406
head: 1082258359995a8511b6c7a3f959b6434aaf75eb
built-by: claude-opus-5-5
requested: 2026-12-12T21:40:13+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-network.code.1 <file>`.

## Note from the requester

Version: 0.37.0 (BREAKING)

Builder claude-opus-5-5, head 1082258359995a8511b6c7a3f959b6434aaf75eb, rebased onto main bd7e1df8 (after
sandbox-door-image landed; CHANGELOG.md was the only conflict, merged into one 0.37.0 section in commit fda24978).

Tasks: all 5. 1 `ContainerRuntime::remove_network` -> `NetworkRemoval` (Removed, Absent, InUse) on Docker and the fake;
Docker's answer for used-up address pools tested on this Mac: a 400 "all predefined address pools have been fully
subnetted", matched by message so an older Docker's 404 also maps to Conflict (the test briefly used up the pools, then
cleaned up). 2 `ContainerJob::networks`. 3 `RunNetwork`, `RUN_LABEL`, `AGENTS_VERSION` 3, contract snapshots
regenerated. 4 the E2E step and teardown. 5 versions, changelog, handoff.

Checks before the rebase: fmt; workspace clippy and cicada-containers all-features clippy; cargo test --workspace with
PostgreSQL 5032 passed; feature-builds.sh; openspec validate --strict; E2E on Docker 29.4: AgentRunDockerTest 7 passed
and the new ContainerDockerTest remove_network step (the rest of ContainerDockerTest not run; that E2E ran before the
version bump, same code). After the rebase: fmt; workspace clippy; cargo test -p cicada-containers -p cicada-agents
--all-features 553 passed; cicada-examples --test docs 11, --test skill 18; openspec validate.

Departures: the state is unchanged, so to "count from 0" a job with networks first inspects its container on removal;
if it is missing, the container was removed earlier and errors keep counting; jobs without networks remove as before.
A container that ended notStarted from a Conflict (an existing network of that name with other flags) still tries to
remove that network on Remove, as the design says; harmless with run-unique names. Design review Q1 (Factory's and
skynet's Docker 28) is still with the owner.

Breaking: a host's own ContainerRuntime implements remove_network; agent runs need Docker 28, about 30 at once by
default (address pools); AGENTS_VERSION 3. Docs: handed off, no blockers.

# Design

Factory's mirrors are made with `--ref-format=reftable`, so the runner's clone (`check_out` in
`crates/cicada-sandbox/src/runner.rs`) fails with the git 2.39 of Debian bookworm (proposal). Debian trixie ships git
2.47, which reads reftable from 2.45 on. Version: 0.40.1, not breaking; `Release: now` (the owner's F3 yes,
2026-12-13).

## Decisions

1. **Trixie for both Debian targets.** In `images/agent/Dockerfile`, `command` builds on `debian:trixie-slim` and
   `claude-code` on `node:24-trixie-slim`. Nothing else in the stages changes: `apt-get install ca-certificates git`,
   `useradd` and the folders are the same on trixie. Claude Code stays at 2.1.346. The `build`, `sandbox` and `door`
   stages are not Debian and stay as they are. Not taken: installing a newer git from backports on bookworm
   (bookworm's regular security support ended in 2026, and backports gives no fixed git version); building git from
   source (slow, and ours to keep patched).

2. **Tags, not digests.** The bases stay tags (`debian:trixie-slim`, `node:24-trixie-slim`), as the bookworm ones
   were. A digest would not make a build from a release tag repeatable. `apt-get install git` takes git and its
   packages from the live trixie archives at build time, whatever the base. A digest would fix only the base layers
   and the Node 24.x.y version. Its cost is real: the base's own fixes, such as libc or OpenSSL, would wait until
   someone raises the digest, and nothing in the loop does that. An image that runs the model's code needs those fixes
   more than a fixed base. git stays 2.47.x, as trixie is Debian's stable release. Not taken: pinning by digest, as
   the door's `alpine:3.25@sha256:…` is. The door keeps its pin; it is out of scope here (design review, round 1,
   B1).

3. **A test of the mirror Factory has.** A new E2E scenario in `AgentRunDockerTest`
   (`e2e/tests/suite/agent_run_docker.rs`) runs the image's git where it matters: the runner's clone, and the second
   clone of the changes step (`clone --bare --shared` in `changes.rs`). The host's git makes the mirror as Factory
   does. A repository made with `git init --ref-format=reftable` gets one commit and two branches whose names differ
   only in case. `git clone --mirror --ref-format=reftable` of it, a bare repository, is the mount. The test runs one
   command run on the `command` image and one on `claude-code` (`node.run` already runs a command on that image, as
   `claude_code_runs_in_its_image` does). Each run checks the commit out with `"changes": true`, and writes
   `git rev-parse HEAD` of `/work` into `/out/result.json` under a schema. Each answers `completed`, with that commit
   as its result and as its changes' base. The transcript's own `Checking out` line would show the commit even on a
   failure, so the result is what proves it (round 1, notes 1 and 2). The host's git must be 2.45 or later to make the
   mirror. The test does not parse the version: a failing `git init --ref-format=reftable` panics with a message that
   names that need (note 3). The E2E README lists the need with the other prerequisites; `e2e/README.md` is not
   docs-owned.

## Tests

E2E: the scenario of `specs/agent-image`. The suite's other agent scenarios run on the new images unchanged; the
patch scenario (`a_run_gives_back_its_changes_as_a_patch`) checks that the runner's git still builds an applying
patch on 2.47. The fake Claude image builds `FROM` the suite's `claude-code` image, so it moves to trixie with it.
There is no unit test: only the E2E crate's Rust changes.

## Breakage

No API, wire or contract change. A host that builds its own image `FROM` the `command` or `claude-code` target gets
trixie's packages. A CHANGELOG line under 0.40.1 says so, and names git 2.47. It promises no fixed
package versions (round 1, B1).

Handoff to the docs session:

- `docs/guide/agents.md`, "Build an agent image": the own-image example's `FROM debian:bookworm-slim` becomes
  `debian:trixie-slim`. A line says the runner checks out with the image's own git, and a mirror made with
  `--ref-format=reftable` needs git 2.45 or later.
- The upgrade guide: rebuild the `command` and `claude-code` images from v0.40.1.

No doctest, link, guarantee row or skill route breaks: the guide's Dockerfile block is not a Rust doctest.

## Design review

Round 1 (`agent-images-trixie.design.1`, not yet): B1, decision 2's reason was false. A digest fixes the base layers
only; apt takes git from the live archive. Folded by dropping the pin (decision 2): its one real gain did not pay for
stale bases. Notes taken: the result under a schema in place of the transcript (1), `changes: true` and a bare reftable
mirror with two branches that differ only in case (2), no version parsing (3), and the proposal brought up to date (4).
Note 5 is gone with the pin. The question whether Factory's runs use `changes: true` needs no answer: the test covers
both clones. No second round: decision 2 got simpler and the test sharper, and nothing else changed.

## Landing

Code review round 1 passed. Its note 2 was checked at landing, outside the suite: the host's git 2.54 made a bare
`--mirror --ref-format=reftable` mirror with branches `mr/Fix` and `mr/fix`. Mounted read-only, `debian:bookworm-slim`
(git 2.39.5) refuses to clone it with `unknown repository extension found: refstorage`, while `debian:trixie-slim`
(git 2.47.3) clones it and resolves `HEAD`. Note 1, a long line in `e2e/README.md`, was dropped: it is wording only.

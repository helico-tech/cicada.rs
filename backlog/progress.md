# Progress

The notes of the work loop (ADR 0109). The loop reads Direction and the end of the Log at every start.

## Direction

The owner's standing decisions. Only the owner's word changes this section.

- 2026-12-24. Cicada need not be enterprise grade. Optimise for the experience and the speed of developing with it:
  launching actor systems and durable flows quickly, with containers. Breaking changes are allowed.
- 2026-12-24. Fix everything that makes sense from the two reviews of that day (the developer-experience review and
  the audit), and build the full TypeScript layer in this repository (ADR 0108).
- 2026-12-24. OpenSpec is removed; work is tracked in `backlog/` (ADR 0109). Builders and reviewers are subagents on
  `claude-opus-5-6`.
- Pushing `main`: no standing yes. Commit locally; ask before a push.
- A release, a tag, publishing a package or an image: no standing yes.

## Decisions

What was decided where the owner or a brief left a choice open: the date, the task, the decision.

- 2026-12-24, backlog. The order: audit fixes first, the TypeScript package beside them from the start, then dev
  mode, flows, containers, the smaller API changes, the stock server and the rest of TypeScript.
- 2026-12-24, backlog. The lease routes, `fixtures/`, the referee and the committed `docs/openapi.json` stay: the
  TypeScript layer needs them. The developer-experience review had proposed to cut them.
- 2026-12-24, backlog. Not planned, with the reason:
  - Collapsing `Turn`'s `_with` and `_raw` variants into builders: a rename across every actor, guide and consumer
    for little gain.
  - Moving `placement`, `node_down` and `job_graph` behind a feature, a permissive dev profile for the agents'
    security stack, and moving the agents to a repository of their own: each removes or moves something users may
    hold, so each needs the owner.
  - Dropping versioned contracts: `dev` replaces a changed contract (D02); `serve` keeps the check.
  - From the audit's smaller findings: the dead-letters actor rewriting its whole list on every failure; the Docker
    runtime inspecting every labelled container every 2 seconds; the job graph taking a late result from a deleted
    run of the same name.
  - An optional disk limit for agent runs: Docker can enforce one only on some storage drivers. A09 documents the
    risk.
  - Browsers calling a node directly (CORS, a narrow token scope): the owner has not asked for it.
- 2026-12-24, T01. The package is `@helico-tech/cicada`, one package with four entries. It is attached to releases
  as a tarball; publishing to a registry waits for the owner.
- 2026-12-24, L03. The catalog's door keys move to a `door` section; they are not kept in both places.
- 2026-12-24, A13. Added after the first E2E run on Colima and placed before the other crate tasks: until it lands,
  every gate on this machine is red on one test.

## For the owner

Questions, blocked tasks, and what waits for a yes.

- Nothing waits.

## Machine

What the owner's machine gives the loop, checked on 2026-12-24.

- Docker is Colima, its `default` profile: `colima start`. The other profiles there belong to other
  projects; the loop starts and stops neither. New shells have `DOCKER_HOST` for the default profile's socket.
- Colima's containers see the home folder, the `Development` folder of the external disk and `/nix/store`. They do
  not see the temp folder of macOS, so the gate runs with `TMPDIR` under the home folder (see the Gate section of
  the work skill).
- `python3` is 3.15, `node` is 26, `cargo-deny` is 0.20.2 in `~/.cargo/bin`.
- The E2E suite on Colima, on `919c4403` with `TMPDIR` under the home folder: 108 of 109 tests pass, in 506 s with
  the first image builds. The one that fails is
  `AgentRunDockerTest::a_run_checks_out_of_a_reftable_mirror_on_both_images`; A13 has the cause. A gate before A13
  lands is red on that test alone: that is known, and not the batch's doing.

## Found

Problems seen outside the task at hand that did not become a task.

## Log

One line per landed task and per gate run: the date, the id, what users get.

- 2026-12-24. The backlog was written: 50 tasks in 8 phases. Nothing is built yet.
- 2026-12-24. On the owner's yes: the two hooks of the retired docs session were removed, the pre-push hook was
  installed again at the repository's new path, and the stale worktree entries were pruned.

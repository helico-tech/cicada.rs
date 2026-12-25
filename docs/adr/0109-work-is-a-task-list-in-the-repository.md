# 0109. Work is a task list in the repository

Date: 2026-12-24

## Status

Accepted (2026-12-24, the owner's decision). Supersedes [ADR 0010](0010-openspec-for-work-tracking.md),
[ADR 0045](0045-docs-handoff-between-loops.md),
[ADR 0055](0055-one-change-loop-a-fast-lane-and-batched-releases.md) and
[ADR 0073](0073-two-builders-in-the-change-loop.md). One gate per batch stays
([ADR 0083](0083-one-gate-per-batch.md)), and so does the local gate ([ADR 0046](0046-local-checks-and-releases.md)).
The rule of [ADR 0070](0070-openspec-files-reuse-a-full-pass.md) now names `backlog/` in place of `openspec/`.

## Context

The process had grown heavier than the work. Of 2,580 commits, 65% touched no code. A test fix of 17 lines took five
commits: ready, build, record, archive, release. Every change needed a proposal, a design, spec deltas, tasks, a docs
handoff and an archive, and a second session had to write its prose. That session's hooks pointed at a worktree that
no longer existed, so no commit could be made in the main checkout at all.

The owner's direction of 2026-12-24: Cicada need not be enterprise grade; optimise for the speed of developing with
it and on it; breaking changes are allowed; OpenSpec limits more than it enables.

Anthropic's guidance for long work by agents is small: keep state in a structured file, keep notes as free text, use
git as the log and the checkpoint, give every task a check, start each session by reading those, and never remove or
weaken a test to make it pass
([long-running agents](https://www.anthropic.com/engineering/effective-harnesses-for-long-running-agents),
[state across context windows](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices),
[Claude Code best practices](https://code.claude.com/docs/en/best-practices)).

## Decision

1. **The tasks are a file.** `backlog/tasks.json` holds every task in order, one per line: id, status, phase, what it
   touches, what it comes after, title and brief. `scripts/backlog.py` prints the state, names what may start next,
   changes a status and checks the file; its check runs with the script tests, so a broken list fails the gate.
2. **A brief per task.** `backlog/briefs/<id>-<name>.md` holds the problem, the change, `Done when` with a check for
   each line, and what is out of scope. It is the whole description of a task: no proposal, no spec delta, no handoff.
3. **Notes as text.** `backlog/progress.md` holds the owner's direction, what the loop decided, what landed, what it
   found and what waits for the owner.
4. **One loop.** The skill `/work` takes the tasks that may start and has up to three builders at once, each a
   subagent in its own worktree on the branch `task/<id>`. Two tasks that touch the same crate or area are never
   built at once, but for two in `cicada` that change different files (the owner, 2026-12-25); a task that touches `*`
   is built alone. A fresh reviewer subagent, which reads and runs but cannot edit, checks each built task against its
   brief. Builders and reviewers run on `claude-opus-5-6`, but for builders of tasks without a design step that touch
   only `ts`, `examples`, `e2e` or `scripts`: those run on Sonnet (the owner, 2026-12-25).
5. **Design where it matters.** A task marked `"design": true` gets a `## Design` section in its brief from its
   builder before any code. The loop reads it in the owner's place, against the brief and the direction, answers,
   and writes the decision down. Other tasks have no design step.
6. **One commit per task.** The loop lands a reviewed task as one squashed commit that also marks it done. After
   every five tasks, and when nothing is in work, it runs the gate with E2E on the tip.
7. **Docs go with the change.** The builder writes what a user must learn into the guides in the same branch, and the
   reviewer checks it against the code. The docs session, its hooks and `scripts/docs-maintenance.py` are retired.
8. **The owner keeps what leaves the machine or cannot be undone:** pushing `main`, a release, a tag, publishing a
   package or an image, removing a feature no brief names, and what a guarantee promises. A standing yes is a line
   under Direction in `backlog/progress.md`.
9. **The list only grows.** A status changes through `scripts/backlog.py set`, and a task may be added. A task is
   never deleted or rewritten to fit what was built: one that turned out wrong is `dropped` with a note.
10. **`openspec/` is removed**, with `scripts/status.py`, `scripts/review.py`, the skills `change-loop` and
    `review-loop`, and the `.reviews/` folder. Git keeps them: the last commit that holds them is `919c4403`
    (release 0.40.2). Its three open proposals are the tasks L01 to L03.

## Consequences

- A small fix is one task, one builder, one review and one commit.
- A builder and its reviewer are the same model. Before, a change was reviewed by the other model family
  (ADR 0073), which catches mistakes both instances of one model would make. What stands against that now: a
  reviewer with a fresh context that cannot edit, a failing test before each fix, the gate with E2E, the fixtures and
  the referee. The owner can ask for a review in another harness at any time: a branch and its brief are all it needs.
- The loop decides more on its own. Every such decision is one line in `backlog/progress.md`, to read afterwards.
- Design history is no longer kept as documents. The reasons that last go into ADRs, as before; the rest is in the
  brief of the task and in git.

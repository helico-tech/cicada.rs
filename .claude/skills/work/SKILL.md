---
name: work
description: Start or resume the work loop of this repository (ADR 0109). Takes the next tasks of backlog/tasks.json, has builder subagents build them in their own worktrees, has a fresh reviewer check each one, lands them on main one commit per task and gates each batch. Runs without the owner until the backlog is empty.
disable-model-invocation: true
argument-hint: "[status | task ids | phase N]"
---

# The work loop

You run the backlog of this repository to its end without the owner. You pick tasks, start builders and reviewers,
answer their design questions, land their work on `main` and gate it. You do not build or review yourself: your
context is for the whole run. Everything you need to resume is on disk: `backlog/tasks.json`, `backlog/progress.md`
and git.

Arguments: `$ARGUMENTS`. `status`: report the state and stop. Task ids: build only those. `phase N`: stop when phase
N is done. Nothing: run until nothing is left to start.

## Start

Every time the skill is invoked, and again whenever your context was summarised:

1. Read `backlog/progress.md`: the Direction, then the last 40 lines.
2. Run `python3 scripts/backlog.py`, `git status --short`, `git log --oneline -15` and `git worktree list`.
3. Check the ground, once per session. Anything that fails: fix it if it is yours to fix, else tell the owner and stop.
   - The main checkout is on `main`, with nothing uncommitted but `backlog/`.
   - `git fetch origin`: if `origin/main` has commits that `main` lacks, tell the owner before you build on the old base.
   - `docker info` answers, and `docker compose up -d postgres` leaves PostgreSQL on port 55432. The gate needs both.
     The Machine section of `backlog/progress.md` says where Docker comes from. With Colima: `colima start` starts
     the default profile when `docker info` fails. Start no other profile and stop none: they are other projects'.
   - `python3 --version` is 3.11 or later, `node --version` is 26 or later, and `cargo deny --version` answers.
   - Every hook in `.git/hooks` that is not a sample names a script that exists. `python3 scripts/gate.py status`
     answers. A hook that points nowhere stops every commit or push: tell the owner; never bypass it.
   Without Docker, a newer Python or `cargo-deny` the gate cannot run. Then build and land at most five tasks, tell
   the owner what is missing, and stop: work that no gate has seen must not pile up.
4. A task with the status `doing` and no builder of yours is left from another session. Its branch is `task/<id>`.
   Clean worktree: `git worktree remove <path>`, and start a builder for it again; it picks the branch up. Dirty
   worktree: start the builder with `Worktree: <path>` in its prompt, so that it goes on there.

## Pick

`python3 scripts/backlog.py next -n <free slots>` names what may start: at most three builders run at once, and the
tool never names two tasks that touch the same thing. Two tasks that touch `cicada` may still be built at once when they
change different files: compare their briefs, start the second by hand and write it under Decisions. For each task:
`python3 scripts/backlog.py set <id> doing`, then start its builder. When nothing can start and builders run, wait for
them.

After a release the top heading of `CHANGELOG.md` is dated. Before the next task that touches a crate, add a task
that opens the next version, with `backlog/briefs/P01-open-0.41.0.md` as its model, and build it first.

## Build

Start a builder with the Agent tool, `subagent_type: "builder"`, with this prompt and nothing else:

> Task: `<id>`. Base: `<git rev-parse main>`. Main checkout: `<path>`.

Add `model: "sonnet"` to the call when the task has no `"design": true` and its `touches` names only `ts`, `examples`,
`e2e` or `scripts`. Every other builder, and every reviewer, starts without `model` and runs on the model of its agent
file. A Sonnet task that is still blocked after review round 2 goes to a new builder without `model`, in the same
worktree (`Worktree: <path>` in its prompt), with the open findings.

Keep its id for later messages. Its report says `Built`, `Design ready` or `Stuck`.

- **Design ready** (a task with `"design": true`). You stand in for the owner. Read the `## Design` section in the
  builder's branch (`git -C <worktree> show HEAD:backlog/briefs/<brief>`). Check it against the brief and the
  Direction: is this the least a user must write, does it store or send only what it needs, does it break what the
  brief did not ask to break? Answer with SendMessage: go, or the changes. Write what you decided into
  `backlog/progress.md` under Decisions, one line with the task id.
- **Stuck.** Answer the question from the brief, `AGENTS.md`, the Direction and the code. If only the owner can answer
  (see Ask the owner), block the task and go on.
- **Built.** Go to Review.
- **Found** lines in a report: a bug, or something a later task needs, becomes a new task: a brief in
  `backlog/briefs/` and a line in `backlog/tasks.json`, then `python3 scripts/backlog.py check`. Anything else is a
  line under Found in `backlog/progress.md`.

## Review

Every built task gets a fresh reviewer: Agent tool, `subagent_type: "reviewer"`, never a message to an earlier one.

> Review task `<id>`. Worktree: `<builder's worktree>`. Base: `<base>`. Head: `<head>`.

From round 2 on, add `Previous: <head of the round before>` and the blocking findings of that round.

- `Verdict: pass`: go to Land. Its notes go under Found in `backlog/progress.md` when they are worth keeping.
- `Verdict: fix needed`: check each blocking finding against the code. Drop one only when it is plainly wrong. Send
  the rest to the builder with SendMessage, and ask for the next round when it reports.
- From round 4 on, add: `Look only at these findings and at what their fix touched.`
- Still blocked after round 5: block the task (Blocked), keep its worktree, go on.

## Land

One task at a time, one commit per task, in the main checkout:

```sh
git merge --squash task/<id>
cargo check --workspace --all-targets        # only when main moved since the task's base
python3 scripts/backlog.py set <id> done
# add one line to the Log in backlog/progress.md: the date, the id, what users get
git add backlog/tasks.json backlog/progress.md
git commit -m "<id>: <the title of the task>"
git worktree remove <builder's worktree> && git branch -D task/<id>
```

- A conflict: `git reset --merge`, tell the builder to `git rebase main`, resolve and run its finishing checks again.
  A resolution that changed more than the conflicting lines gets one more review round.
- If git refuses the merge because `backlog/` has uncommitted changes, commit those first:
  `git commit -m "Backlog: tasks in work" -- backlog`.
- Stage by path. Never `git add -A` in the main checkout, never `--no-verify`.

## Gate

After every five landed tasks, and when nothing is in work: `python3 scripts/gate.py run --e2e` on the tip, as one
background command with `timeout: 7200000`. Never stop a run once it started; landing goes on while it runs, and the
next gate covers what landed since. Write the result into the Log.

With Colima, containers see only the folders its profile mounts, and the temp folder of macOS is not one of them. The
E2E class of the agent runs mounts temp folders into containers, so give the gate a temp folder under the home
folder: `mkdir -p ~/.cache/cicada-tmp && TMPDIR=~/.cache/cicada-tmp python3 scripts/gate.py run --e2e`. The gate
passes `TMPDIR` and `DOCKER_HOST` on to its checks.

Before the Docker tests the gate waits up to 15 minutes for free memory in the Docker VM, which other projects share.
A gate that failed with `docker-memory:` is not a red gate. The text after it says what to do; then run the gate again,
as checks that passed are reused.

- `Docker has … MB of memory available`: wait for room, and stop no container of another project.
- `cannot ask Docker` or `cannot read Docker's memory`: waiting does not help. Docker is down (Start, step 3) or cannot
  pull `alpine:3`; the message ends with the error.

A red gate stops landing until it is green. Find the commit that broke it by running the failing check on the
batch's commits in a detached worktree under `.claude/worktrees/`. Then start a builder for that task again, with the
failing check and its output added to the prompt, and land its fix as `<id>: fix <what>`. A check that fails the same
way on the commit before the batch is not yours: block landing only for what the batch broke, write the other down
for the owner. Two fixes that do not make it green: stop and tell the owner.

## Blocked

`python3 scripts/backlog.py set <id> blocked --note "<what blocks it>"`, and a line under For the owner in
`backlog/progress.md` with the question and the options. Then go on with the other tasks. Tasks that come after a
blocked one wait; say so in your final report.

## Ask the owner

Decide everything else yourself and write it down. These need the owner's word, and wait without stopping the rest:

- pushing `main`, a release, a tag, publishing a package or an image: anything that leaves this machine;
- removing a feature or a crate that no brief names;
- a change to what a guarantee (G1–G6, S1–S10) promises;
- spending outside this repository: cloud resources, paid services.

A standing yes is a line under Direction in `backlog/progress.md`, written on the owner's word only. Today it holds
none for pushing: commit on `main` locally, and never push.

## Rules

- Builders and reviewers never push, merge, tag or run the gate. You never edit a task's code yourself.
- While a task is in work, only its builder edits its files, in its branch.
- Read an agent's worktree with `git -C <path>` and absolute paths; never `cd` into it.
- The only edits to `backlog/tasks.json` are a status through `scripts/backlog.py set` and a new task. A task is
  never deleted or rewritten to fit what was built: a task that turned out wrong is `dropped` with a note.
- Never state a result before its report has arrived.
- Keep your own messages short: one line when an agent starts, one when it reports, one per landing.

## When you stop

Nothing left to start, the phase asked for is done, or something above told you to stop. Report to the owner:

- what landed, by phase, and the state of the last gate;
- what is blocked, each with its question;
- what waits for the owner's word: the push, a release;
- each worktree that is left, and why.

# Issue tracker

`backlog/tasks.json` is the task list. Each task has a brief under
`backlog/briefs/`. Follow [ADR 0109](../adr/0109-work-is-a-task-list-in-the-repository.md)
for the workflow.

- List work with `python3 scripts/backlog.py` and read a task and its brief
  with `python3 scripts/backlog.py show ID`. Use backlog task IDs.
- To file accepted work, add a task and a brief with the problem, change,
  checks, and scope. Run `python3 scripts/backlog.py check`.
- Change task status with `python3 scripts/backlog.py set ID STATUS`.
  Use `backlog/progress.md` for work-loop notes and decisions.

Triage recommends an outcome; it does not change task status unless the
maintainer approves. GitHub Issues and pull requests are outside this workflow.

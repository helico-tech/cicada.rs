---
name: work
description: Start or resume Cicada’s work loop, or show backlog status.
disable-model-invocation: true
---

# Cicada work loop in Pi

Read [the shared work loop](../../../.claude/skills/work/SKILL.md) in full. Use the arguments supplied to `/work`
or `/skill:work` in place of its literal `$ARGUMENTS`. After compaction reread both files and recover the original scope.

- `status` is read-only: run Start steps 1 and 2, report the backlog, worktrees and `python3 scripts/gate.py status`, then stop.
- For task IDs or `phase N`, verify them against `backlog/tasks.json` and stay in scope. If a prerequisite outside
  the selection is needed, report it and stop rather than broadening the run. Reject invalid arguments.
- Only an explicitly empty selection runs the whole backlog. If the selection is unclear, ask first.

For a build, follow the shared loop, including its owner approvals, with these Pi substitutions:

1. Before changing status, verify `subagent_agents` lists `worker` and `reviewer`. Check for active runs with
   `subagent_status` before recovering work. Stop if delegation is unavailable or another loop owns the checkout.
   New worktrees see committed files only: ensure selected tasks and briefs are committed on `main` before dispatch.
2. In place of Claude worktree isolation, create a detached checkout with `git worktree add --detach "<absolute path>" <base>`
   under `.claude/worktrees/` in the main checkout. Reuse an existing task checkout on resume. Verify its path and
   branch before handing it to a builder. Never discard changes. On a dirty resume, continue in place without switching
   branches or rebasing over local changes.
3. Replace Agent calls with `subagent`, `context: "fresh"`, `cwd` set to the absolute task checkout, no automatic
   worktree and no Claude model override. Use Pi's configured models. Start independent builds asynchronously.
   Prefix each shared prompt with the absolute path of the role file to read and follow (body only):
   `worker` uses [builder](../../../.claude/agents/builder.md); `reviewer` uses [reviewer](../../../.claude/agents/reviewer.md).
   Include the resume exception above when needed. Extend an existing Design section rather than duplicating it.
   Each review round gets a new reviewer in the builder's checkout, never a fork of the builder.
4. Keep task IDs, run IDs, paths and base commits together. Use `subagent_wait` for outstanding work, `subagent_reply`
   for blocking questions, `subagent_steer` for active builders and `subagent_resume` for completed builders, tracking
   the returned ID. Verify the reported head before review and landing. Never land while a child still uses the checkout.
5. Pi bash timeouts are in seconds. Run the gate in the background with output and exit status in a unique scratch
   directory outside the checkout. Record its path and tip for recovery. Check the exit status and gate evidence
   before reporting success; a background launch is not a pass. Never start overlapping gates.

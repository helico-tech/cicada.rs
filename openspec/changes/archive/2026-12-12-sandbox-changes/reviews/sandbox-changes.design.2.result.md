Verdict: not yet

## Blocking

B1. Decision 3 is bypassed four ways; each ran the agent's script in `add -A` or `diff` (git 2.54; a, b also bookworm's 2.39.5, uid 10001):
- a. `extensions.*` is kept, so `extensions.worktreeConfig` makes git read `.git/config.worktree` (`core.fsmonitor` ran).
- b. `extensions.partialClone=ssh://h/x` plus a deleted blob: `diff` lazy-fetches; ssh runs the `ProxyCommand` of `/home/agent/.ssh/config`.
- c. `.git/commondir`: git reads that folder's `config` instead.
- d. A `.git` folder without `HEAD` passes the check; discovery takes `/work` as a bare repository with the agent's `/work/config` (`core.worktree`, `core.fsmonitor`).

Do: write the format the runner's clone had (recorded before the program), never read the agent's file; `error` on another extension or a `commondir`; `GIT_DIR=/work/.git`, `GIT_WORK_TREE=/work`; `-c protocol.allow=never`; a scenario each.

B2. The boundary assumes the agent cannot write `git`, its libraries, `/etc/ld.so.preload` or a `PATH` folder before git (`Command::new("git")`, `runner.rs:321`). True for agent-image's uid 10001; false for an own image running the agent as root or with `~/.local/bin` on `PATH` (Claude Code's native installer). Decide: check it (`error` when uid 0 or git or its folder is writable), or only document it.

B3. Round 1's B3 is half fixed: a stop during the 60-second step is open, against the 10-second stop. My pick: SIGTERM kills git, removes `/out/changes/`, ends `stopped`; a scenario.

## Notes

1. Changes take up to half of `outputBytes` from the agent's files before `end.json`: a run that fit now fails `noEndFile`. Copy `outputBytes + 2 × maxBytes` when asked, or document it.
2. Decision 6's env overrides an identity in the image's gitconfig or set by the agent.
3. A folder with its own `.git` lands in the patch as a gitlink, not files (tested).

## Not checked

Builds; Docker's real copy order; other git versions.

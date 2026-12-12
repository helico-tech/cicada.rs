Verdict: not yet

## Blocking

B1. The copy loses `end.json` (decision 2: `tooLarge`, "written last"). `agent-run` copies `/out` under one byte limit for all files, path by path (`fake.rs:641`), so `changes/*` comes before `end.json` and `result.json`. A bundle just under `maxBytes` (= `outputBytes`) pushes both out: `failed noEndFile`, not "as its program did". `changes.json` sorts first, so the store can say `written` for a skipped bundle. Do: a budget that leaves room, or a folder that sorts last; the node says `written` only for stored files; scenarios.

B2. Git runs the agent's code after the kill, against sandbox-runner's "Nothing runs after the program". The agent owns `/work/.git/config` and `~/.gitconfig`: in my test `git add -A` ran a clean filter and `core.fsmonitor`. It can rewrite `result.json` or hang. Do: `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1`, `-c core.fsmonitor=false`, `--no-ext-diff --no-textconv`, a time limit, a second kill after the step; a scenario.

B3. A stop or timeout is undecided. The step runs on the stop path with ~7 of 10 seconds left. Skip it on a stop (my pick), or bound it; a scenario.

## Notes

1. An empty temporary index drops tracked files that `.gitignore` matches: the patch deletes them (tested). Start from the agent's index or `read-tree HEAD`.
2. `base..HEAD` already handles a HEAD that is not a descendant; "HEAD whole" carries the whole history. Drop it.
3. Files the agent put in `/out/changes/` stay after `none`. Clear the folder first, links not followed.
4. Decisions 3 and 5 have no scenario. "Unless the image sets them": env or gitconfig?
5. An agent that breaks `.git` turns a valid run into `runnerFailed`, which blames the runner.

## Questions

Q1. A stopped or timed-out run: no changes (my pick), or changes within the time left?

## Not checked

Builds, tests; Docker's real order (used the fake's); git 2.39 (tested 2.54).

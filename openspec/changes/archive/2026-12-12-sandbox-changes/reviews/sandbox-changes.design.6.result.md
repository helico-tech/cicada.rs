Verdict: not yet

## Blocking

1. The step's 60-second limit has no requirement text or scenario (decision 2; sandbox-runner delta). It matters: a FIFO named `.gitignore` in `/work` blocks `git add -A` forever (checked, git 2.54), so without the bound the run ends `timedOut` at the node's limit and loses its result; a build without the bound passes every scenario. Add the bound to the requirement, and a scenario: a step's git that does not end in time is killed, `changes` holds an `error` and `patch: none`, no `/out/changes/`, and the run ends as its program did.

## Notes

1. Add a scenario that a new file `.gitignore` matches is left out.
2. agent-run delta: its "room" omits decision 7's 64 KiB and two entries; its scenario checks bytes only. "Ended … `programFailed`" should read "`failed` with the reason `programFailed`"; `RunOutcome` has none.
3. The main requirement "Nothing runs after the program" (sandbox-runner) no longer holds by its title: modify it in the delta. The agent-spec delta does not place `changes.checkout` in the check's order.
4. Decision 3's reason for LFS pointers ("no network to fetch the object") may not hold: git-lfs reads a local-path remote without network (standalone file adapter; not verified). The break is named; correct the reason.
5. About six tasks. Past 5, move decision 8 into its own small `cicada-sandbox` change.

## Questions for the owner

- Q1: Do Factory's or skynet's repositories use Git LFS? Then every checkout gets pointers. My pick: check before building.

## Not checked

Git 2.39 on Linux; a mirror of another user. On git 2.54 (macOS) the step ran no filter or fsmonitor of `/work/.git`, failed on an empty nested repository, gave no diff for an unpopulated submodule, and its patch passed `git apply --check`. No cargo; earlier reports unread.

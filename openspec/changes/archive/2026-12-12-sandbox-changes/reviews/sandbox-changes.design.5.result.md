Verdict: not yet

**Blocking**

B1. The checkout and the step read files differently (design 3; `runner.rs` `git()`). The checkout's git uses the image's system and user config; the step clears both. An image with Git LFS (`git lfs install --system`) or `core.autocrlf` converts files at checkout; the step, without the clean side, sees each as changed. Tried (git 2.54): a checkout filter, no edit, gives a patch of every filtered file. Pick (a): every checkout's git gets the step's cleared environment (LFS files stay pointers). (b): the step reads the system config: keeps LFS, runs the image's filters. Add a scenario: such a filter, no edit, `patch: none`.

B2. "Never reads the agent's `.git`" (proposal, What Changes; the "A broken repository" scenario; ADR 0105's index row) contradicts design 3. Through `sub/.git` with `gitdir: /work/.git`, git reads that repository's HEAD, refs and config: an unknown `extensions.*` in `/work/.git/config` made `git add` fail (tried). No filter, hook or fsmonitor ran (tried). Word them all, and ADR 0105's "uses none of the config", as "runs nothing the agent's repository configures, uses none of its index".

**Notes**

1. Cap the step's `error` (git's stderr, 1 KiB) and the patch while written: a long stderr pushes `end.json` past 64 KiB (`noEndFile`); an uncapped diff can fill the disk.
2. A run file with `changes` and no `checkout`: say `badInput`.
3. Decision 2's removal of `/out/changes/`: only in a run that asks.
4. The `-32700` scenario: put a nested `"id"` first; "a flat scan" reads two ways.
5. Name an E2E step (`AgentRunDockerTest` has no checkout): git 2.39, a mirror of another uid, the second kill as process 1, the move on overlayfs.

**Questions:** none.

**Not checked:** git 2.39; builds and tests; real Git LFS (a filter stood in); the SDK's field order.

Verdict: not yet

**Blocking**

B1. Nested repositories (design 3; sandbox-runner requirement). With git 2.54 and the planned commands: (a) `git init sub` without a commit makes `git add -A` exit 128 ("does not have a commit checked out"): every change is lost, where design 3 promises a gitlink; (b) a `sub/.git` file `gitdir: /work/.git` makes git read `/work/.git`'s HEAD (no filter or fsmonitor ran), so "never reads the agent's `.git`" cannot hold. Fix: say (a) ends in `error`, in the guide too; narrow the requirement to "never uses the agent's config, hooks, attributes or index".

B2. The step's failure has no scenario. Decisions 2 and 5 give `error` (60 s, git fails), untested, and `patch` beside `error` is unsaid. Add one (B1 (a) triggers it): `patch: none`, no `/out/changes/`, the program's outcome.

**Notes**

1. Write the patch outside `/out`; after the second kill, clear `/out/changes` without following links, then move it in. Else step code can recreate or swap it.
2. `tests/runner.rs` is never process 1, so "A process started during the step" is untestable there. Kill each step git's process group, or name the Docker test.
3. Resolve the commit to its full id at checkout, for `read-tree`, `diff` and `base`: the bare clone keeps branches in `refs/heads/`, so a hex-named branch resolves differently.
4. "Room for the patch": full `outputBytes` plus a patch just under `maxBytes` leaves `end.json` no room. Count it as the agent's or add 64 KiB; the 1000-entry cap applies too.
5. Handoff: architecture.md rows, the AGENTS.md map, ignored untracked files left out, older images refusing `changes`. ADR 0105: the second kill assumes the runner has only the agent's rights.

**Questions:** none.

**Not checked:** git 2.39 (bookworm); builds and tests (none run); MCP notes against the SDK; Docker's archive order.

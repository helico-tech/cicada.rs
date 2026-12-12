# Design

When a run on a Git checkout asks for it, the runner gives back what the agent changed in `/work` as one patch in
`/out/changes/` (ADR 0097, part 10; ADR 0105). The host applies it; the agent never gets a credential that writes. The
runner builds the patch in a fresh repository of its own and reads `/work` as plain files: it runs nothing the
agent's repository configures and uses none of its index (the owner's pick S1: A), and kills every other process again after it, so nothing that runs during the step can do
more than the agent's own program could. It also takes the four notes of `sandbox-mcp`'s code review. Version: the
batch's unreleased version; nothing breaks.

## Decisions

1. **The spec asks.** `RunSpec` gains `changes: bool` (default false); the check refuses it without a checkout
   (`changes.checkout`, after `checkout.mount` and before `schema.invalid` in the check's order). The node writes it into `RunFile` as `changes: {maxBytes}`, with `maxBytes` a quarter of the
   run's `outputBytes`, and leaves it out when false, so an older image fails only on a run that asks (`sandbox-runner`
   decision 1). The runner ends a run file with `changes` and no `checkout` as `badInput` (round 5, note 2). `AGENTS_VERSION` rises by one (0.36.1 released it), as the spec is in both host types' contracts; with
   `agent-inputs` in the same unreleased batch, the two share one rise.

2. **When.** After the program and the kill of every other process, before the session copy and the result check,
   and only when the program ended by itself: on a stop or a timeout there are no changes. A stop during the step kills
   its git and ends the run `stopped`, as a stop during the program does (review 2, B3). The step has 60 seconds, out
   of the run's time limit; past them it records an `error`. When a run that asks for changes gets no patch, the
   runner removes `/out/changes/` without following a link, so nothing the agent left there looks like its output; a
   run that does not ask leaves `/out` as the agent wrote it (round 5, note 3).

3. **One patch from a clean repository** (S1: A). After the kill the runner creates a new folder outside `/work`, and
   in it a bare clone of the checkout's read-only mirror that shares its objects (`git clone --bare --shared`, trusted
   as the checkout's clone is). With `GIT_DIR` that clone, `GIT_WORK_TREE=/work` and an index file of its own:
   `git read-tree <commit>`, so tracked files that `.gitignore` matches stay, then `git add -A`, then
   `git diff --cached --binary --no-ext-diff --no-textconv <commit>`. Each git gets a cleared environment: `HOME` an
   empty new folder, the runner's own `PATH`, `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1`,
   `-c core.hooksPath=/dev/null`. Git skips every entry named `.git` in a work tree, so it runs nothing the agent's
   repository configures (no hook, filter, driver or fsmonitor) and uses none of its index (round 5, B2: git does read
   a nested `.git`, see below, and an unknown `extensions.*` there can fail the step, which then records an `error`).

   **The checkout reads files as the step does** (round 5, B1, option (a)). The checkout's git gets the same cleared
   environment, its trust of the mirror staying on its command line (`-c safe.directory=`): no system or user config
   of the image, so no filter, LFS smudge or `core.autocrlf` changes a file at the checkout that the step, without a
   clean side, would see as an edit. A file stored through Git LFS stays its pointer: the node's mirror holds no LFS
   objects, and with the image's config off no LFS filter runs (round 6, note 4). Neither Factory nor skynet uses LFS
   (round 6, Q1, checked in the loop on 2026-12-12). This holds for every checkout, with or without `changes`; the changelog says so. A folder with its own `.git` that is not ignored is in the patch as a gitlink, not as its files (git's own
   rule; git reads that `.git`'s `HEAD` to name it, a `gitdir:` file pointing at `/work/.git` included); one without a
   commit makes `git add` fail, and the step records an `error` (round 4, B1). Untracked files that `.gitignore`
   matches are left out. The fresh index hashes every file of the checkout once. The commit is the full id the runner
   resolved at the checkout, before the program (`rev-parse --verify <commit>^{commit}`), so a short id or a branch
   with a hex name in the clone cannot name another commit (round 4, note 3). The patch holds the folder as it is, committed or not: the agent's
   commits and their messages are not given back, and an agent that should explain its change says so in its result.

4. **Then the kill again** (round 3, B2, option (a)). Each git runs in a process group of its own, which the runner
   kills when that git ends; and as process 1, the runner kills and reaps every other process once more after the
   step, before the session copy and the result check. The first works outside process 1 too, so the runner's own
   tests see it (round 4, note 2). The git it runs can be the agent's (an
   image whose user can write git or a folder above it, or that runs the agent as root), and so can whatever git
   starts; after the second kill it has done nothing the agent's program could not have done, and the patch is the
   agent's output in any case. So the runner needs no check of root or of who can write git. Outside process 1 (the
   runner's own tests) the second kill is skipped, as the first after the program is. Not taken: checking the owner and mode of every folder up to git
   (round 3, B2 (b): one more list to keep complete).

5. **What the runner writes.** `/out/changes/changes.patch`, which `git apply` applies to the checked-out commit;
   none when empty, none over `maxBytes`: the runner reads git's output and stops at `maxBytes` plus one byte, so a
   large diff never fills the disk (round 5, note 1). The step writes it outside `/out`; after the second kill the runner clears
   `/out/changes/` without following a link and moves the patch in, so nothing that ran during the step can swap it
   (round 4, note 1). The record goes into `end.json`, which the runner writes last:
   `RunnerEnd.changes = {base, patch, error?}`, `patch` being `written`, `none` or `tooLarge`, `error` git's stderr
   cut at 1 KiB, so `end.json` stays within the node's 64 KiB (round 5, note 1). Any failure of the step
   records `error` with `patch: none` and leaves no `/out/changes/`, and the run ends as its program did (review 1,
   note 5; round 4, B2). No `changes.json`: a file in `/out` can be
   the agent's after a stop (round 3, B1).

6. **The node** takes `RunnerEnd.changes` only from an end it trusts: the container exited, the end passed the check
   against the container's exit (`endMismatch`), and the run ended `completed`, `invalidOutput`, or `failed` with the reason `programFailed` (round 6, note 2).
   `RunEnd` gains `changes`, with the patch `written` only when the output store holds `changes/changes.patch`, else
   `lost`, so a host knows without reading the store what to apply.

7. **Room in the copy.** The copy of `/out` keeps Docker's archive order, not path order, under one byte limit. When
   the run asks for changes, the node copies up to `outputBytes + maxBytes + 64 KiB` and two more entries than the
   1,000, so the patch and `end.json` fit whenever the agent's own files keep within `outputBytes` and the entry limit
   (review 2, note 1; round 3, B3; round 4, note 4).

8. **`sandbox-mcp`'s notes**, in `cicada-sandbox`: `runner::run`'s rustdoc says it registers its own binary as the
   `mcp` server, and the module docs name the MCP config, `submit_result` and the partial file; each problem of a
   refused `submit_result` is cut at 1 KiB; a request line too deep for serde_json answers with the top-level `id`
   when a flat scan finds one (the SDK writes `id` after `params`, so a nested `id` comes first; round 3, note 2), so
   Claude Code's call does not wait for its timeout; the handoff names the `$id` caveat of `submit_schema`.

Not taken: a bundle of the commits with git hardened against the agent's repository (S1: B); no changes (S1: C); a git
identity for the agent's commits (commits no longer count, and it overrode the image's; review 2, note 2).

## Breakage

- Nothing breaks: new optional fields in the spec, `RunFile`, `RunnerEnd` and `RunEnd`; contracts change as decision
  1 says. The checkout no longer reads the image's git config (decision 3), a change of behaviour for an image with
  LFS or `core.autocrlf` set system-wide; the changelog names it.
- E2E (round 5, note 5): a step in `AgentRunDockerTest` with a checkout of a local repository and `changes: true`,
  whose command edits a tracked file, adds one and starts a process that outlives it; it checks that the patch applies
  to the commit (`git apply --check` on the host) and that `end.json`'s `changes` says `written`. Only Docker shows the
  image's git (2.39), a mirror of another user, the second kill as process 1 and the move into `/out`.
- Handoff: the changes in the crate's guide (asking, the patch and `git apply` on the commit, `tooLarge`, `lost`,
  nested repositories as gitlinks and an empty one as an `error`, ignored untracked files left out, commits not kept,
  the 60 seconds in the run's time, the copy's room, an older image refusing `changes` with `badInput`), the
  `AGENTS_VERSION` note (2) in the upgrade guide, the rows of `cicada-sandbox` and `cicada-agents` in
  `docs/architecture.md` and the runner's entry in the `AGENTS.md` map, the `$id` caveat. ADR 0105's row is in the ADR
  index.

## Design review

Round 1 (`sandbox-changes.design.1`, not yet): the output limit per file and `lost`; git without the agent's config;
no changes on a stop. Round 2 (`sandbox-changes.design.2`, not yet): git still read the agent's repository four ways
and the agent could replace git: the owner chose one patch from a clean repository (S1: A); a stop during the step.
Round 3 (`sandbox-changes.design.3`, not yet): B1 the record in `end.json`, taken from a trusted end only; B2 a second
kill instead of checks of git (option (a)); B3 the limit's wording and Docker's copy order. Notes taken: the top-level
`id`, the step's time and hashing, no walk for nested repositories, the handoff, the requirements in `agent-run`.
R3-Q1 decided in the loop: ADR 0105 records the departure from ADR 0097 part 10. Round 4 (`sandbox-changes.design.4`, not yet): B1 nested
repositories as git treats them, an empty one an `error`, and the requirement narrowed to the agent's config, hooks and
index; B2 the step's failure, with a scenario. Notes taken: the patch moved in after the second kill, a process group
per git, the full commit id, `end.json`'s room and the entries, the handoff, ADR 0105's assumption. Round 5
(`sandbox-changes.design.5`, not yet): B1 the checkout gets the step's cleared environment, so a filter of the image
changes nothing; B2 "never reads the agent's `.git`" reworded as "runs nothing it configures, uses none of its index".
Notes taken: `error` cut at 1 KiB and the patch capped while read, `changes` without a checkout `badInput`,
`/out/changes/` removed only for a run that asks, a nested `id` first in the scenario, an E2E step. Round 6
(`sandbox-changes.design.6`, not yet): B1 the 60-second limit in the requirement, with a scenario. Notes taken: a new
ignored file, the copy room and `failed` with `programFailed` in the agent-run delta, "Nothing runs after the program"
modified, the check's order, the reason LFS files stay pointers. Q1 decided in the loop: no consumer uses LFS. The fix
was a spec gap with its scenario, so no round 7.

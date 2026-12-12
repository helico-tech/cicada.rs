# Design

When a run on a Git checkout asks for it, the runner gives back what the agent changed in `/work` as one patch in
`/out/changes/` (ADR 0097, part 10). The host applies it; the agent never gets a credential that writes. The runner
builds the patch in a fresh repository of its own and reads `/work` as plain files: it never opens the agent's `.git`
(the owner's pick S1: A, after design review 2 ran the agent's code through git four ways). This settles the detail of
ADR 0097 part 10, whose status leaves it to the design: one patch, no bundle of the new commits. It also takes the four
notes of `sandbox-mcp`'s code review. Version: the batch's unreleased version; nothing breaks.

## Decisions

1. **The spec asks.** `RunSpec` gains `changes: bool` (default false); the check refuses it without a checkout
   (`changes.checkout`). The node writes it into `RunFile` as `changes: {maxBytes}`, with `maxBytes` a quarter of the
   run's `outputBytes`, and leaves it out when false, so an older image fails only on a run that asks (`sandbox-runner`
   decision 1). `AGENTS_VERSION` rises by one (0.36.1 released it), as the spec is in both host types' contracts; with
   `agent-inputs` in the same unreleased batch, the two share one rise.

2. **When.** After the program and the kill of every other process, before the session copy and the result check,
   and only when the program ended by itself: a stop or a timeout before the step gives no changes. A stop during the
   step kills its git, removes `/out/changes/` and ends the run `stopped`, as a stop during the program does (review
   2, B3). The step has 60 seconds; past them it ends with an `error` (decision 4).

3. **One patch from a clean repository** (S1: A). The runner:
   - before the program, resolves `git` from its own `PATH` and reads its `--exec-path`; it runs that file only;
   - refuses the step (an `error`) when it runs as root, or when it can write that file, its folder or the exec path:
     an agent that could replace git would run as the runner (review 2, B2). An image whose user can write the system
     libraries is outside this check; the guide says so;
   - walks `/work` without following links and refuses the step when a `.git` is found below its top: git would read a
     nested repository as a gitlink (review 2, note 3);
   - after the kill, so no process of the agent's is left to touch it, creates a new folder outside `/work` and in it a
     bare clone of the checkout's read-only mirror that shares its objects (`git clone --bare --shared`, trusted as
     the checkout's clone is);
   - with `GIT_DIR` that clone, `GIT_WORK_TREE=/work` and an index file of its own: `git read-tree <commit>`, so
     tracked files that `.gitignore` matches stay, then `git add -A`, then
     `git diff --cached --binary --no-ext-diff --no-textconv <commit>`.

   Every git gets a cleared environment: `HOME` an empty new folder, `PATH` the folder of that git and `/usr/bin:/bin`,
   `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1`, `-c core.hooksPath=/dev/null`, and after the clone
   `-c protocol.allow=never`. Git skips every entry named `.git` in a work tree, so the agent's repository is never
   read; with no config of the agent's, `.gitattributes` names no filter or driver that runs. The patch holds the folder
   as it is, committed or not: the agent's commits and their messages are not given back, and an agent that should
   explain its change says so in its result.

4. **What the runner writes**, into `/out/changes/`, which it first removes without following a link:
   - `changes.patch`: the diff of decision 3, which `git apply` applies to the checked-out commit; none when empty;
   - `changes.json`: `{base, patch, error?}`, `patch` being `written`, `none` or `tooLarge`.

   A patch over `maxBytes` is not kept (`tooLarge`). Any failure or refusal of the step writes `changes.json` with
   `error`, and the run ends as its program did (review 1, note 5).

5. **The copy of `/out`** goes in path order with one byte limit, and `changes/` sorts before `end.json`. When the run
   asks for changes, the node copies up to `outputBytes + maxBytes + 64 KiB`, so the patch takes no room from the
   agent's files (review 2, note 1). The node reads `changes.json` and reports the patch `written` only when the output
   store holds it, else `lost`.

6. **`RunEnd` gains `changes`**, the node's reading of `changes.json` (decision 5) when the run asked and the file is
   there, checked as the result is (small, no NUL), so a host knows without reading the store what to apply.

7. **`sandbox-mcp`'s notes**, in `cicada-sandbox`: `runner::run`'s rustdoc says it registers its own binary as the
   `mcp` server, and the module docs name the MCP config, `submit_result` and the partial file; each problem of a
   refused `submit_result` is cut at 1 KiB; a request line too deep for serde_json answers with the `id` read by a
   flat scan of the line when it has one, so Claude Code's call does not wait for its timeout; the handoff names the
   `$id` caveat of `submit_schema`.

Not taken: a bundle of the commits with git hardened against the agent's repository (S1: B; that list was bypassed in
both rounds); no changes at all (S1: C); a git identity for the agent's commits (round 1's decision 6: commits no
longer count, and it overrode an identity the image set, review 2, note 2).

## Breakage

- Nothing breaks: a new optional field in the spec, `RunFile` and `RunEnd`; contracts change as decision 1 says.
- Handoff: the changes in the crate's guide (asking, the patch and `git apply` on the commit, `tooLarge`, `lost`, what
  refuses the step: root, a writable git, a nested repository; commits are not kept), the `$id` caveat.

## Design review

Round 1 (`sandbox-changes.design.1`, not yet): a quarter of the output limit per file and `lost`; git without the
agent's config; no changes on a stop (Q1). Notes taken: an index read from the commit, the folder cleared first, a
broken `.git` as an `error`. Round 2 (`sandbox-changes.design.2`, not yet): B1 git still read the agent's repository
four ways, and B2 an agent that can write git: the owner chose one patch from a clean repository (S1: A, decision 3);
B3 a stop during the step (decision 2). Notes: the copy's room (decision 5), no identity, nested repositories refused.

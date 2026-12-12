# Design

When a run on a Git checkout asks for it, the runner gives back what the agent changed in `/work` as files in
`/out/changes/`: a Git bundle of the new commits and a patch of the rest (ADR 0097, part 10). The host applies them;
the agent never gets a credential that writes. It also takes the four notes of `sandbox-mcp`'s code review. Version:
the batch's unreleased version; nothing breaks.

## Decisions

1. **The spec asks.** `RunSpec` gains `changes: bool` (default false); the check refuses it without a checkout
   (`changes.checkout`). The node writes it into `RunFile` as `changes: {maxBytes}`, with `maxBytes` a quarter of the
   run's `outputBytes`, and leaves it out when false, so an older image fails only on a run that asks (`sandbox-runner`
   decision 1). When the version that brought `AGENTS_VERSION` is released before this change lands, it rises by one,
   as the spec is in both host types' contracts.

2. **When.** After the program and the kill of every other process, before the session copy and the result check
   (`sandbox-runner` decision 5), and only when the program ended by itself: on a stop or a timeout there are no
   changes (review Q1, decided in the loop), so the stop path keeps its seconds.

3. **Git without the agent's code** (review B2). The agent controls `/work/.git` and `$HOME`. Before the step the
   runner checks that `/work/.git` is a folder, not a link or a file; renames `/work/.git/config` aside and writes its
   own, keeping only `core.repositoryformatversion` and `extensions.*`, read with `git config --file`, which runs
   nothing; and runs every `git` with `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1`, `-c
   core.hooksPath=/dev/null`, and `--no-ext-diff --no-textconv` on the diff. With no config, `.gitattributes` names no
   filter that runs. The whole step has 60 seconds; then, as process 1, the runner kills every other process again.

4. **What the runner writes**, into `/out/changes/`, which it first removes without following a link:
   - `commits.bundle`: `git bundle create` of `<commit>..HEAD` when `HEAD` has commits the checked-out one has not;
     none otherwise.
   - `uncommitted.patch`: a temporary index (`GIT_INDEX_FILE`) read from `HEAD` (`git read-tree`), so tracked files
     that `.gitignore` matches stay, then `git add -A` into it and `git diff --cached --binary HEAD`: changed, deleted
     and untracked files, binary ones as Git binary patches. None when empty. The agent's own index is not touched.
   - `changes.json`: `{base, head, commits, bundle, patch, error?}`, `bundle` and `patch` each `written`, `none` or
     `tooLarge`.

   A file over `maxBytes` is not kept (`tooLarge`). Any failure of the step, a broken `.git` included, writes
   `changes.json` with `error` and the run ends as its program did (review note 5).

5. **The copy of `/out`** goes in path order with one byte limit, and `changes/` sorts before `end.json` (review B1):
   the quarter of `outputBytes` per file keeps the runner's own changes from pushing `end.json` out. The node reads
   `changes.json` and reports a file `written` only when the output store holds it, else `lost`.

6. **Commits need a name.** With a checkout, the program's environment gets `GIT_AUTHOR_NAME` and
   `GIT_COMMITTER_NAME` (`agent`) and the emails `agent@cicada.invalid`, each only when the runner's own environment
   (the image's `ENV`) does not set it, so a commit the agent makes does not fail for want of an identity.

7. **`RunEnd` gains `changes`**, the node's reading of `changes.json` (decision 5) when the run asked and the file is
   there, checked as the result is (small, no NUL), so a host knows without reading the store what to apply.

8. **`sandbox-mcp`'s notes**, in `cicada-sandbox`: `runner::run`'s rustdoc says it registers its own binary as the
   `mcp` server, and the module docs name the MCP config, `submit_result` and the partial file; each problem of a
   refused `submit_result` is cut at 1 KiB; a request line too deep for serde_json answers with the `id` read by a
   flat scan of the line when it has one, so Claude Code's call does not wait for its timeout; the handoff names the
   `$id` caveat of `submit_schema`.

## Breakage

- Nothing breaks: a new optional field in the spec, `RunFile` and `RunEnd`; contracts change as decision 1 says.
- Handoff: the changes in the crate's guide (asking, the three files, applying them with `git fetch` and `git apply`,
  `tooLarge`), the `$id` caveat.

## Design review

Round 1 (`sandbox-changes.design.1`, not yet): B1 a quarter of the output limit per file and `lost` (decision 5); B2
git without the agent's config, a time limit and a second kill (decision 3); B3 no changes on a stop (decision 2, Q1
decided in the loop). Notes taken: an index read from `HEAD`, no whole-history bundle, the folder cleared first,
scenarios for the identity and the notes, a broken `.git` as an `error`.

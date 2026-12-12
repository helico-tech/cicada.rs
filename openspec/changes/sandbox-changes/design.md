# Design

When a run on a Git checkout asks for it, the runner gives back what the agent changed in `/work` as files in
`/out/changes/`: a Git bundle of the new commits and a patch of the rest (ADR 0097, part 10). The host applies them;
the agent never gets a credential that writes. It also takes the four notes of `sandbox-mcp`'s code review. Version:
the batch's unreleased version; nothing breaks.

## Decisions

1. **The spec asks.** `RunSpec` gains `changes: bool` (default false); the check refuses it without a checkout
   (`changes.checkout`). The node writes it into `RunFile` as `changes: {maxBytes}`, with `maxBytes` the run's
   `outputBytes`, and leaves it out when false, so an older image fails only on a run that asks (`sandbox-runner`
   decision 1). When the version that brought `AGENTS_VERSION` is released before this change lands, it rises by one,
   as the spec is in both host types' contracts.

2. **What the runner writes**, after the program and the kill of every other process, before the session copy and
   the result check (`sandbox-runner` decision 5), so nothing changes `/work` meanwhile:
   - `commits.bundle`: `git bundle create` of `<commit>..HEAD` when `HEAD` moved past the checked-out commit; none
     when it did not. A `HEAD` that is not a descendant of the commit gives a bundle of `HEAD` whole, and
     `changes.json` says so (`rebased: true`).
   - `uncommitted.patch`: `git add -A` into a temporary index (`GIT_INDEX_FILE`, so the agent's own index is left
     as it was), then `git diff --cached --binary HEAD`: staged, unstaged and untracked files, binary files as Git
     binary patches, so `git apply` restores them. None when empty.
   - `changes.json`: `{base, head, commits, rebased, bundle, patch}`, `bundle` and `patch` each `written`, `none` or
     `tooLarge`. Written last, so a host that finds it finds the other two complete.

   A file over `maxBytes` is not kept (`tooLarge`), as the copy of `/out` stops at its limit; the run still ends as
   its program did. A `git` failure ends the run `runnerFailed`, as the host asked for changes it cannot get.

3. **Commits need a name.** When there is a checkout, the program's environment gets `GIT_AUTHOR_NAME`,
   `GIT_COMMITTER_NAME` (`agent`) and the emails `agent@cicada.invalid`, unless the image sets them, so a commit the
   agent makes does not fail for want of an identity.

4. **`RunEnd` gains `changes`**, the parsed `changes.json` when the run asked and the file is there (checked as the
   result is: small, no NUL), so a host knows without reading the store what to apply.

5. **`sandbox-mcp`'s notes**, in `cicada-sandbox`: `runner::run`'s rustdoc says it registers its own binary as the
   `mcp` server, and the module docs name the MCP config, `submit_result` and the partial file; each problem of a
   refused `submit_result` is cut at 1 KiB; a request line too deep for serde_json answers with the `id` read by a
   flat scan of the line when it has one, so Claude Code's call does not wait for its timeout; the handoff names the
   `$id` caveat of `submit_schema`.

## Breakage

- Nothing breaks: a new optional field in the spec, `RunFile` and `RunEnd`; contracts change as decision 1 says.
- Handoff: the changes in the crate's guide (asking, the three files, applying them with `git fetch` and `git apply`,
  `tooLarge`), the `$id` caveat.

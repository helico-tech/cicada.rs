# Docs handoff for sandbox-changes

Version: 0.36.3. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A run on a Git checkout can give back its changes in `/work` as one binary patch against the checked-out commit
(ADR 0105, which replaces the bundle of commits of ADR 0097 part 10). New public items: `RunSpec::changes` (bool,
left out of the JSON when false), the refusal `changes.checkout`, `RunEnd::changes` with `RunChanges { base, patch,
error }` and `PatchState` (`written`, `none`, `tooLarge`, `lost`) in `cicada-agents`; `RunFile::changes` with
`Changes { max_bytes }` (`RunFile::changes(max_bytes)`), `RunnerEnd::changes` with `ChangesEnd { base, patch, error }`
and `PatchState` (`written`, `none`, `tooLarge`) in `cicada-sandbox`. `AGENTS_VERSION` goes from 1 to 2.

The checkout itself changed for every run: git runs in a cleared environment, so the image's system or user git
config no longer applies to it, and the commit is resolved to its full id before the program.

In `cicada-sandbox mcp`: each problem of a refused `submit_result` is cut at 1 KiB, and a request line nested deeper
than serde_json's 128 levels is answered `-32700` with its top-level `id`. `runner::run`'s rustdoc names the MCP
config and says it registers its own binary as the `mcp` server.

Proven by `crates/cicada-sandbox/tests/runner.rs` (from `changes_without_a_checkout_are_bad_input` and
`committed_and_loose_changes_come_back_as_one_patch` to `a_stop_during_the_step_kills_its_git`), the tests
`a_trusted_end_gives_its_changes` and `an_end_that_is_not_trusted_gives_no_changes` of
`crates/cicada-agents/src/end.rs`, `a_run_that_asks_answers_its_changes` and
`the_copy_has_room_for_the_patch_and_the_end` of `crates/cicada-agents/tests/run.rs`,
`changes_without_a_checkout_are_refused_before_the_schema` of `tests/spec.rs`, the `mcp` tests
`each_problem_is_cut_at_1_kib` and `a_line_too_deep_is_answered_with_its_top_level_id`, and the E2E step
`a_run_gives_back_its_changes_as_a_patch` of `AgentRunDockerTest`. No guarantee row changes.

## 1. Asking for the changes

**Where.** `docs/guide/agents.md`, `The run spec and its catalog`: the spec's fields, and the list of the spec's own
rules (the line that names `checkout.commit`, `checkout.mount`).
**Text.** A spec with a checkout can set `"changes": true`: the run then gives back what the agent changed in `/work`
as one patch against the checked-out commit. Without a checkout the spec is refused with `changes.checkout`, checked
after `checkout.mount` and before `schema.invalid`. The patch may be at most a quarter of the run's `outputBytes`.
**Caveats.** An image built before 0.36.3 refuses the `changes` field of `run.json`: only a run that asks for changes
fails there, as `failed` with `badInput`. Rebuild the image from 0.36.3 before asking.

## 2. The changes in the answer

**Where.** `docs/guide/agents.md`, `How a run ends`: after the paragraph on `outputs`, `usage`, `session`, `model` and
`lastSeq`.
**Text.** A run that asks for changes has `changes` in its `RunEnd`: `base`, the full id of the checked-out commit;
`patch`, one of `written` (the output store holds `/out/changes/changes.patch` under the run's `outputs`), `none`
(nothing changed, or the step failed), `tooLarge` (over a quarter of `outputBytes`, not kept) or `lost` (the runner
wrote it, but the store does not hold it); and `error`, when the runner's step failed, git's message cut at 1 KiB. The
node takes `changes` only from an end it trusts: the container exited, `end.json` matched its exit code, and the run
ended `completed`, `invalidOutput`, or `failed` with `programFailed`. A stopped, timed-out or otherwise failed run has
none. Apply the patch with `git apply` (it is a binary patch: `git apply` handles binary files) on a checkout of
`base`; the host decides whether and where, as the agent has no credential that writes.
**Caveats.** `PatchState` is `non_exhaustive`: give a `match` a `_` arm. The agent's commits and their messages are not
given back: the patch is the folder as it is, committed or not. An agent that should explain its change says so in its
result.

## 3. What the patch holds, inside the container

**Where.** `docs/guide/agents.md`, `Inside the container`, `The folders`: the `/in` item (`run.json`'s fields) and the
`/out` item; and `Stopping a run` for the step's kill.
**Text.**

- `run.json` may hold `"changes": {"maxBytes": N}`, only with a checkout; without one the runner ends `badInput`.
- When the program ended by itself, the runner builds one binary patch of `/work` against the checked-out commit, with
  untracked files and without the files `.gitignore` leaves out; a tracked file that `.gitignore` matches stays. It
  builds it in a fresh bare clone of the read-only mirror, with `/work` as its work tree and an index of its own, so it
  runs nothing the agent's repository configures (no hook, filter, diff driver or fsmonitor) and uses none of its
  index. Each git it runs has an empty `HOME`, the runner's `PATH`, no global or system config and no hooks.
- A folder below `/work` with its own `.git` that is not ignored is in the patch as a gitlink (git's rule), not as its
  files; one whose repository has no commit fails the step with an `error`.
- The step has 60 seconds, out of the run's time limit; past them its git is killed and the step records an `error`.
  Each git runs in a process group of its own, killed when it ends, and as process 1 the runner kills every other
  process again after the step, before it copies the session and checks the result.
- `/out/changes/changes.patch`, which `git apply` applies to the commit; none when nothing changed, when the patch is
  over `maxBytes` (`tooLarge`) or when the step failed. The runner clears `/out/changes/` first, without following a
  link, so nothing the agent left there looks like its output; a run that does not ask leaves `/out` as the agent
  wrote it.
- `end.json` gains `changes`: `{"base", "patch": "written" | "none" | "tooLarge", "error"?}`. The step's failure ends
  the run as its program did.
- A stop (SIGTERM) before or during the step gives back no changes: its git is killed, `/out/changes/` is removed and
  `end.json` has no `changes`.

**Caveats.** The step hashes every file of `/work` again, so a file stored with CRLF in the commit under an explicit
`text eol=lf` attribute shows in the patch though the agent never touched it (git's own rule: `git status` shows it
modified right after a clone). The copy of `/out` keeps Docker's archive order: for a run that asks, it keeps 1,002 entries and
`outputBytes` plus `maxBytes` plus 64 KiB, so the patch and `end.json` fit whenever the agent's own files keep within
`outputBytes` and 1,000 entries. Update the bullet "A large `/out` can lose `end.json`" in `How a run ends` to say so.

## 4. The checkout without the image's git config

**Where.** `docs/guide/agents.md`, `Inside the container`, `The folders`, the `/work` item; and `Build an agent image`,
near the comment on git.
**Text.** The runner checks the commit out with git in a cleared environment: no system or user git config of the
image applies, so no filter, Git LFS smudge or `core.autocrlf` changes a file in `/work`. A file stored through LFS
stays its pointer: the node's mirror holds no LFS objects. The commit is resolved to its full id before the program.
**Caveats.** A change of behaviour for an image with LFS or `core.autocrlf` set system-wide, for every checkout.

## 5. The rolling upgrade to 0.36.3

**Where.** `docs/how-to/upgrading.md`, the 0.36.3 section (new), as in the 0.36.1 section's paragraph on
`AGENTS_VERSION`; and `docs/guide/agents.md`, `Versions`.
**Text.** The agent run and container types' contracts change once, in a rolling upgrade. `AGENTS_VERSION` goes from 1
to 2, as the spec gains `changes` and `RunEnd` gains `changes`. The first 0.36.3 node to start replaces both types'
registrations; the host raises no `VERSION`. A run saved by 0.36.2 reads unchanged, as both fields are left out when
unset. Record the contract snapshots of the run and container types again with `CICADA_UPDATE_CONTRACTS=true`: their
version rises by one. In `Versions`: `AGENTS_VERSION` is 2 since 0.36.3, which added the spec's `changes` and
`RunEnd::changes` (1 since 0.36.1, 0 in 0.36.0). Images must be rebuilt from 0.36.3 for runs that ask for changes, and
every checkout no longer reads the image's git config (item 4).
**Caveats.** `RunSpec`, `RunEnd`, `RunFile` and `RunnerEnd` are `non_exhaustive`, so Rust code compiles unchanged.

## 6. The built-in tools' limits

**Where.** `docs/guide/agents.md`, `The built-in tools`, the `submit_result` item.
**Text.** Each of the first 20 problems a refused `submit_result` names is cut at 1 KiB, as it quotes the wrong
value. Caveat on the tool schema: `submit_result`'s input schema drops the output schema's root `$id` (and
`$schema`), and a nested `$id` or a `$dynamicRef` is not rewritten, so a schema that resolves references through a
nested `$id` or `$dynamicRef` may not resolve in the tool schema; the runner's own check at the end uses the schema as
it is.
**Caveats.** None.

## 7. The map and the architecture

**Where.** `AGENTS.md`, `Map`: the rows of `crates/cicada-sandbox` and `crates/cicada-agents`; `docs/architecture.md`,
the rows of `cicada-sandbox` and `cicada-agents`.
**Text.**

- `AGENTS.md`, `crates/cicada-sandbox`: add to `run_file` `Changes`, `ChangesEnd` and `PatchState`; to `runner` "the
  checkout in a cleared git environment, the step of the changes"; and a private module `changes` (the runner's git
  in a cleared environment and a process group of its own; the step that builds the patch).
- `AGENTS.md`, `crates/cicada-agents`: `end` (`RunEnd`, `RunChanges`, `PatchState` and how a run ended).
- `docs/architecture.md`, `cicada-sandbox`: after "kills every other process before it checks `/out/result.json`":
  when `run.json` asks for changes and the program ended by itself, the runner gives them back as one binary patch of
  `/work` against the checked-out commit in `/out/changes/`, built in a fresh bare clone of the read-only mirror that
  runs nothing the agent's repository configures, and kills every other process again after it; the record is in
  `end.json` (ADR 0105). The checkout reads no git config of the image.
- `docs/architecture.md`, `cicada-agents`: the spec can ask for `changes` with a checkout; `RunEnd::changes` comes
  only from a trusted end, `lost` when the store lacks the patch; the copy of `/out` has room for the patch and
  `end.json`. `AGENTS_VERSION` is 2 since 0.36.3.

**Caveats.** None.

## Blocking

None.

## Status

Ran: `cargo test -p cicada-sandbox --all-features`, `cargo test -p cicada-agents --all-features`, the E2E class
`AgentRunDockerTest` (6 passed), `cargo test -p cicada-examples --doc`, `--test docs` and `--test skill`, all passing
with no prose changed. Everything above is proposed text; no protected prose is written yet.

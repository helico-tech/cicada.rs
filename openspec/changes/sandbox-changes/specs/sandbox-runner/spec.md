## ADDED Requirements

### Requirement: The runner gives back the changes in the checkout

When the run file asks for changes and the program ended by itself, the runner SHALL write to `/out/changes/` one
binary patch of the work folder against the checked-out commit, untracked files included, after every other process
has stopped, built in a fresh repository of its own that never reads the agent's `.git`, and SHALL record the step in
`end.json`. It SHALL kill every other process again after the step.

#### Scenario: Committed and loose changes

- **WHEN** the program makes one commit, then edits a tracked file and adds an untracked binary file
- **THEN** `changes.patch`, applied with `git apply` to the checked-out commit, gives all three changes, and
  `end.json`'s `changes` says `patch: written` with the commit as `base`

#### Scenario: Nothing changed

- **WHEN** the program changes nothing
- **THEN** `end.json`'s `changes` says `patch: none`, and `/out/changes/` does not exist

#### Scenario: Too large

- **WHEN** the patch is over the run file's `maxBytes`
- **THEN** it is not kept, `changes` says `patch: tooLarge`, and the run ends as its program did

#### Scenario: The agent's repository is not read

- **WHEN** the program sets a clean filter and `core.fsmonitor` in `/work/.git/config`, sets
  `extensions.worktreeConfig` with a `config.worktree`, writes a `.git/commondir`, and edits a file
- **THEN** none of them runs during the step, and the patch holds the file's real content

#### Scenario: A broken repository

- **WHEN** the program replaces `/work/.git` with a link, and edits a file
- **THEN** the patch holds the edit, as the step never reads `/work/.git`

#### Scenario: A process started during the step

- **WHEN** the git the runner runs starts a process that would rewrite `/out/result.json` a second later
- **THEN** the second kill ends it before the result check, and the result is the program's

#### Scenario: A stopped run

- **WHEN** the run is stopped while the program runs, after the program wrote files into `/out/changes/`
- **THEN** `end.json` has no `changes`, `/out/changes/` is removed, and the run ends `stopped`

#### Scenario: A stop during the step

- **WHEN** the run is stopped while the step's git runs
- **THEN** the git is killed, `/out/changes/` is removed, and the run ends `stopped`

#### Scenario: A tracked file that `.gitignore` matches

- **WHEN** a tracked file matches `.gitignore` and the program leaves it alone
- **THEN** the patch does not delete it

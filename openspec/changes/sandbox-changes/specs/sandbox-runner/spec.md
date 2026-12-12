## ADDED Requirements

### Requirement: The runner gives back the changes in the checkout

When the run file asks for changes and the program ended by itself, the runner SHALL write to `/out/changes/` one
binary patch of the work folder against the checked-out commit, untracked files included, and `changes.json`, after
every other process has stopped. It SHALL build the patch in a fresh repository of its own, never read the agent's
`.git`, and refuse the step when the agent could have replaced the git it runs.

#### Scenario: Committed and loose changes

- **WHEN** the program makes one commit, then edits a tracked file and adds an untracked binary file
- **THEN** `changes.patch`, applied with `git apply` to the checked-out commit, gives all three changes, and
  `changes.json` says `patch: written`

#### Scenario: Nothing changed

- **WHEN** the program changes nothing
- **THEN** `changes.json` says `patch: none`, and no other file is written

#### Scenario: Too large

- **WHEN** the patch is over the run file's `maxBytes`
- **THEN** it is not kept, `changes.json` says `patch: tooLarge`, and the run ends as its program did

#### Scenario: The agent's repository is not read

- **WHEN** the program sets a clean filter and `core.fsmonitor` in `/work/.git/config`, sets
  `extensions.worktreeConfig` with a `config.worktree`, writes a `.git/commondir`, and edits a file
- **THEN** none of them runs during the step, and the patch holds the file's real content

#### Scenario: A broken repository

- **WHEN** the program replaces `/work/.git` with a link, and edits a file
- **THEN** the patch holds the edit, as the step never reads `/work/.git`

#### Scenario: A nested repository

- **WHEN** the program creates a folder with its own `.git` below `/work`
- **THEN** `changes.json` holds an `error` and no patch, and the run ends as its program did

#### Scenario: A git the agent could replace

- **WHEN** the runner runs as root, or can write its git's folder
- **THEN** `changes.json` holds an `error` and no patch, and the run ends as its program did

#### Scenario: A stopped run

- **WHEN** the run is stopped while the program runs
- **THEN** no changes are written, and the run ends `stopped`

#### Scenario: A stop during the step

- **WHEN** the run is stopped while the step's git runs
- **THEN** the git is killed, `/out/changes/` is removed, and the run ends `stopped`

#### Scenario: A tracked file that `.gitignore` matches

- **WHEN** a tracked file matches `.gitignore` and the program leaves it alone
- **THEN** the patch does not delete it

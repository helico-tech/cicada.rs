## ADDED Requirements

### Requirement: The runner gives back the changes in the checkout

When the run file asks for changes and the program ended by itself, the runner SHALL write to `/out/changes/` a
bundle of the commits after the checked-out one, a binary patch of every other change including untracked files, and
`changes.json`, after every other process has stopped, with git running none of the agent's configuration.

#### Scenario: Commits and loose changes

- **WHEN** the program makes one commit, then edits a tracked file and adds an untracked binary file
- **THEN** `commits.bundle` holds that commit, `uncommitted.patch` applied to the commit restores both files, and
  `changes.json` says `commits: 1`

#### Scenario: Nothing changed

- **WHEN** the program changes nothing
- **THEN** `changes.json` says `bundle: none` and `patch: none`, and no other file is written

#### Scenario: Too large

- **WHEN** the patch is over the run file's `maxBytes`
- **THEN** it is not kept, `changes.json` says `patch: tooLarge`, and the run ends as its program did

#### Scenario: The agent's git configuration

- **WHEN** the program sets a clean filter and `core.fsmonitor` in `/work/.git/config` that would write a file
- **THEN** neither runs during the step, and the patch holds the file's real content

#### Scenario: A broken repository

- **WHEN** the program replaces `/work/.git` with a link
- **THEN** `changes.json` holds an `error`, and the run ends as its program did

#### Scenario: A stopped run

- **WHEN** the run is stopped while the program runs
- **THEN** no changes are written, and the run ends `stopped`

#### Scenario: A commit without an identity

- **WHEN** the program commits in an image that sets no git identity
- **THEN** the commit succeeds as `agent <agent@cicada.invalid>`

#### Scenario: The agent's index

- **WHEN** the program staged a file, left another unstaged, and a tracked file matches `.gitignore`
- **THEN** after the run, `/work`'s index still stages only the first, and the patch does not delete the tracked file

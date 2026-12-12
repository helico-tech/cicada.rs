## ADDED Requirements

### Requirement: The runner gives back the changes in the checkout

When the run file asks for changes, the runner SHALL write to `/out/changes/` a bundle of the commits after the
checked-out one, a binary patch of every other change including untracked files, and `changes.json` last, after the
program and every other process have stopped.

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

#### Scenario: The agent's index

- **WHEN** the program staged a file and left another unstaged
- **THEN** after the run, `/work`'s index still stages only the first

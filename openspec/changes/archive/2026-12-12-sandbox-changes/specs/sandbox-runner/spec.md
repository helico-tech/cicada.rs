## ADDED Requirements

### Requirement: The runner gives back the changes in the checkout

When the run file asks for changes and the program ended by itself, the runner SHALL write to `/out/changes/` one
binary patch of `/work` against the checked-out commit, untracked files included, built in a fresh repository that
runs nothing the agent's repository configures and uses none of its index, and SHALL record the step in `end.json`.
The step SHALL end within 60 seconds, its git killed past them, and SHALL be followed by a kill of every process.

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
- **THEN** the patch holds the edit, as the step uses none of `/work/.git`'s index nor its config

#### Scenario: The step fails

- **WHEN** the program creates a folder with an empty repository of its own below `/work`
- **THEN** `end.json`'s `changes` holds an `error` and `patch: none`, `/out/changes/` does not exist, and the run ends
  as its program did

#### Scenario: A filter of the image

- **WHEN** the image's system git config sets a filter for `*.txt`, and the program edits nothing
- **THEN** `end.json`'s `changes` says `patch: none`

#### Scenario: A long error

- **WHEN** the step's git fails with 100 KiB on stderr
- **THEN** `end.json`'s `changes.error` is at most 1 KiB

#### Scenario: Changes without a checkout

- **WHEN** a run file asks for changes and has no checkout
- **THEN** the run ends `badInput`

#### Scenario: A step that does not end

- **WHEN** the program leaves a FIFO named `.gitignore` in `/work`, so the step's `git add` waits for it
- **THEN** after 60 seconds the step's git is killed, `end.json`'s `changes` holds an `error` and `patch: none`,
  `/out/changes/` does not exist, and the run ends as its program did

#### Scenario: A new ignored file

- **WHEN** the program creates a file that `.gitignore` matches
- **THEN** the patch leaves it out

#### Scenario: A short commit id

- **WHEN** the run file names the commit by a short id and the mirror has a branch whose name is that id
- **THEN** the patch and `base` use the commit the checkout resolved

#### Scenario: A process started during the step

- **WHEN** the git the runner runs starts a process that would rewrite `/out/result.json` a second later
- **THEN** the kill of that git's process group ends it before the result check, also outside process 1, and the
  result is the program's

#### Scenario: A stopped run

- **WHEN** the run is stopped while the program runs, after the program wrote files into `/out/changes/`
- **THEN** `end.json` has no `changes`, `/out/changes/` is removed, and the run ends `stopped`

#### Scenario: A stop during the step

- **WHEN** the run is stopped while the step's git runs
- **THEN** the git is killed, `/out/changes/` is removed, and the run ends `stopped`

#### Scenario: A tracked file that `.gitignore` matches

- **WHEN** a tracked file matches `.gitignore` and the program leaves it alone
- **THEN** the patch does not delete it

## MODIFIED Requirements

### Requirement: Nothing runs after the program

When the program has exited and its stdout and stderr are closed, the runner SHALL kill every process left (its
container's, as process 1; the program's group otherwise) before it copies the session, checks the result and writes
`end.json`. Only the runner's own step of the changes, when the run asks for them, runs git after that kill, and the
runner kills every other process again after it.

#### Scenario: A detached process

- **WHEN** the program starts a background process that writes `/out/result.json` again a second later, and exits
- **THEN** that process is killed before the check, and `end.json` reflects the result as it was at the program's exit

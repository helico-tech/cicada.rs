# sandbox-runner Specification

## Purpose
The agent container's runner (`cicada-sandbox run`, ADR 0097): it reads `/in/run.json`, prepares `/work` and the agent
program's config, runs the harness, streams capped events on stdout, keeps the transcript, the session and `end.json`
in `/out`, and checks the result.

## Requirements

### Requirement: The runner reads one file

`cicada-sandbox run` SHALL read `/in/run.json` with `format` 1, a harness, a prompt, and an optional checkout and
output schema, and take instructions from `/in/instructions/*.md` and skills from `/in/skills/`. A file it cannot
read, another `format`, a field it does not know, or a schema that does not compile SHALL end the run as `badInput`
with exit code 2 before the program starts.

#### Scenario: Another format

- **WHEN** `/in/run.json` has `format` 2
- **THEN** the runner writes `end.json` with `badInput` naming the format, and exits 2

#### Scenario: An unknown field

- **WHEN** `/in/run.json` holds a field `egress` the runner does not know
- **THEN** the run ends as `badInput` naming the field, before the program starts

#### Scenario: A schema that does not compile

- **WHEN** the output schema is `{"type": 5}`
- **THEN** the run ends as `badInput` before the program starts

### Requirement: The runner prepares the work folder

With a checkout, the runner SHALL clone the read-only mount into `/work` and check out the commit; without one,
`/work` SHALL be empty. A commit that is not in the mount SHALL end the run as `badInput`.

#### Scenario: A checkout

- **WHEN** the run names a mounted repository and one of its commits
- **THEN** `/work` holds that commit's files, and the mount is unchanged

#### Scenario: A missing commit

- **WHEN** the commit is not in the mounted repository
- **THEN** the run ends as `badInput` before the program starts

### Requirement: Claude Code gets the run's own config

For Claude Code the runner SHALL use a fresh config folder with settings that skip permission prompts and turn off
non-essential traffic, the instructions joined as its `CLAUDE.md` with the checkout's `CLAUDE.md` after them, and the
skills, and SHALL run it with `--setting-sources user` and permission prompts off.

#### Scenario: Instructions and skills

- **WHEN** a run has `/in/instructions/a.md`, `/in/instructions/b.md` and `/in/skills/review/SKILL.md`
- **THEN** the program sees a `CLAUDE.md` with `a.md` then `b.md`, and the skill `review`

#### Scenario: A checkout's instructions

- **WHEN** the checkout holds `CLAUDE.md`
- **THEN** the config's `CLAUDE.md` ends with it, after the run's own instructions

### Requirement: Events go to stdout and the transcript

The runner SHALL write each event as one JSON line of at most 15 KiB on stdout, cutting the long fields of a larger
one and marking it `cut`, and SHALL write every event but `delta` whole to `/out/transcript.jsonl`.

#### Scenario: A large tool result

- **WHEN** a tool result of 100 KiB is emitted
- **THEN** its stdout line is at most 15 KiB with `"cut": true`, and the transcript holds it whole with the same `seq`

### Requirement: The runner reports how the run ended

The runner SHALL write `/out/end.json` last with the outcome, exit code, reason, session, model, usage and last `seq`,
and exit 0 `completed`, 2 `badInput`, 3 `programFailed`, 4 `invalidOutput`, 5 `stopped` or 6 `runnerFailed`, the
first that applies in that order of precedence: stopped, bad input, program failed, invalid output.

#### Scenario: A valid result

- **WHEN** the program exits 0 and wrote a result that matches the schema
- **THEN** `end.json` says `completed` and the runner exits 0

#### Scenario: An invalid result

- **WHEN** the program exits 0 and wrote a result without a required field
- **THEN** `end.json` says `invalidOutput` naming the field, and the runner exits 4

#### Scenario: A failing program

- **WHEN** the command exits 1 after it wrote a valid result
- **THEN** `end.json` says `programFailed` with exit code 1, and the runner exits 3

#### Scenario: Out of turns

- **WHEN** Claude Code exits 0 with the result reason `error_max_turns`
- **THEN** `end.json` says `programFailed` with that reason

### Requirement: Nothing runs after the program

When the program has exited and its stdout and stderr are closed, the runner SHALL kill every process left (its
container's, as process 1; the program's group otherwise) before it copies the session, checks the result and writes
`end.json`. Only the runner's own step of the changes, when the run asks for them, runs git after that kill, and the
runner kills every other process again after it.

#### Scenario: A detached process

- **WHEN** the program starts a background process that writes `/out/result.json` again a second later, and exits
- **THEN** that process is killed before the check, and `end.json` reflects the result as it was at the program's exit

### Requirement: A stop ends the run cleanly

On SIGTERM the runner SHALL stop the program: as process 1 of its container, with SIGTERM to every other process,
then SIGKILL after 3 seconds; otherwise by dropping the program's run, which kills the program's group at once. It
SHALL keep the session and write `end.json` with `stopped`, within 10 seconds.

#### Scenario: A stopped run

- **WHEN** the runner gets SIGTERM while the program runs
- **THEN** the program ends, `end.json` says `stopped`, and the runner exits 5 within 10 seconds

### Requirement: A Claude Code session is kept

After a Claude Code run the runner SHALL copy the session's file to `/out/session/<session>.jsonl`.

#### Scenario: A finished session

- **WHEN** a Claude Code run ends with session `s-1`
- **THEN** `/out/session/s-1.jsonl` holds the program's session file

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

### Requirement: Claude Code talks to the LLM through the door

When the run file names a door, the runner SHALL wait for the door's `GET /ready` to answer `204` before it starts the
program, whatever the harness, for at most 5 minutes, and SHALL start Claude Code with `ANTHROPIC_BASE_URL` at the
door and `ANTHROPIC_API_KEY` set to the run token, and without `ANTHROPIC_AUTH_TOKEN` or `CLAUDE_CODE_OAUTH_TOKEN`.

#### Scenario: The door becomes ready

- **WHEN** the run file names a door that answers `503`, then `204`
- **THEN** the runner starts Claude Code after the `204`, with the door's URL and the token as its key, and no other
  key

#### Scenario: A door that never answers

- **WHEN** the door does not answer `204` within the time-out
- **THEN** the run ends `runnerFailed` with the cause on stderr, and the program never starts

#### Scenario: A stop while waiting

- **WHEN** the runner gets SIGTERM while it waits for the door
- **THEN** the run ends `stopped`, and the program never starts

#### Scenario: A command run with a door

- **WHEN** a `command` run's file names a door
- **THEN** the runner waits for the door, and starts the program without `ANTHROPIC_BASE_URL` or `ANTHROPIC_API_KEY`,
  with the proxy variables pointing at the door with the run token

#### Scenario: A bad door URL

- **WHEN** the run file's door URL is `https` or has a path
- **THEN** the run ends `badInput`

#### Scenario: No door

- **WHEN** the run file names no door
- **THEN** the runner starts the program as before

### Requirement: The runner points the agent at the door's proxy

With a door, the runner SHALL set `HTTPS_PROXY`, `https_proxy`, `HTTP_PROXY` and `http_proxy` to the door with the
run token for the agent program, and SHALL set `NO_PROXY` and `no_proxy` both to one list: the entries of an image's
own `NO_PROXY` and `no_proxy`, in that order, without duplicates or empty entries, then `localhost`, `127.0.0.1` and
`::1` when missing, then the door's host; in every Claude Code run it SHALL turn off WebFetch's preflight.

#### Scenario: A run with a door

- **WHEN** the run file has a door
- **THEN** the program sees the four proxy variables with the token, and `NO_PROXY` and `no_proxy` both the image's
  entries of the two merged, then the loopback names, then the door's host

#### Scenario: A run without a door

- **WHEN** the run file has no door
- **THEN** the program sees no proxy variable of the runner's

#### Scenario: WebFetch's preflight

- **WHEN** a Claude Code run starts, with a door or without
- **THEN** its `settings.json` sets `skipWebFetchPreflight`

### Requirement: The runner gives Claude Code the door's MCP server

With a door, the runner SHALL add the MCP server `door` to Claude Code's config, at the door's `/mcp` with the run
token as its bearer, beside `cicada`.

#### Scenario: A run with a door

- **WHEN** the run file has a door at `http://door:8080`
- **THEN** Claude Code's MCP config holds `door` of type `http` at `http://door:8080/mcp` with
  `Authorization: Bearer <token>`, and `cicada`

#### Scenario: A run without a door

- **WHEN** the run file has no door
- **THEN** Claude Code's MCP config holds only `cicada`

### Requirement: The runner gives Claude Code its effort

When the run file's Claude Code harness names `effort`, the runner SHALL start Claude Code with `--effort` and that
level; without it, with no `--effort`.

#### Scenario: High effort

- **WHEN** a run file's harness is `{"kind": "claudeCode", "effort": "high"}`
- **THEN** Claude Code's arguments hold `--effort high`

#### Scenario: No effort

- **WHEN** a run file's harness names no `effort`
- **THEN** Claude Code's arguments hold no `--effort`

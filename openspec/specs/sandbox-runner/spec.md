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
`end.json`.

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

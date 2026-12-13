# sandbox-events Specification

## Purpose
The agent sandbox's event model (ADR 0097): one JSON shape for what an agent program does, numbered per run, and the
`Harness` trait with the Claude Code and command harnesses that turn a program's output into those events.

## Requirements

### Requirement: An agent event has one JSON shape

An `AgentEvent` SHALL encode as one JSON object with `seq`, `time`, `kind`, the kind's fields, and `item` and `parent`
when they have a value. The kinds SHALL be `started`, `message`, `thought`, `toolCall`, `toolResult`,
`progress`, `usage`, `delta` and `ended`. Only `delta` SHALL be a kind that is not stored.

#### Scenario: A tool call round-trips

- **WHEN** a `toolCall` event with an item, a name and an input is encoded and decoded
- **THEN** the JSON holds `"kind": "toolCall"`, `name` and `input` beside `seq` and `time`, and decodes to the same
  event

#### Scenario: An unknown kind

- **WHEN** an event with `"kind": "plan"` and a field `entries` is decoded and encoded again
- **THEN** it decodes as an unknown kind, and encodes to the same JSON

### Requirement: Events are numbered from 1 without gaps

A `Sequence` SHALL stamp drafts with `seq` from 1, one higher each time, and the time it stamps them.

#### Scenario: A run's events

- **WHEN** a harness emits five drafts through a `Recorder`
- **THEN** the recorded events have `seq` 1 to 5 in the order emitted

### Requirement: The Claude Code harness maps its stream

`ClaudeCode` SHALL run Claude Code with `stream-json` output and the prompt on stdin, emit `started` when it has
started, and map its lines to events: assistant blocks to `message`, `thought` and `toolCall`, tool results to
`toolResult`, partial text to `delta`, the result to `usage`, and `ended` last with the result's subtype and the
session and model of `init`. `parent_tool_use_id` SHALL become `parent`.

#### Scenario: A recorded run

- **WHEN** the harness runs a program that prints the recorded stream of a run that read a file
- **THEN** the events are `started`, then the assistant's `toolCall`, its `toolResult`, the answer's `message`, with
  `delta`s before it, then `usage` with a cost, and `ended` last with reason `success`, exit code 0, the session and
  the model

#### Scenario: A program that exits before its first line

- **WHEN** the program writes `bad flag` on stderr and exits 1 before any stdout line
- **THEN** the events are `started`, `progress` `bad flag` (err) and `ended` with exit code 1 and no session

#### Scenario: A prompt that looks like an option

- **WHEN** the prompt is `--version`
- **THEN** the program receives it on stdin, and its arguments are only the harness's own

#### Scenario: A run stopped by its turns

- **WHEN** the recorded stream of a run stopped by `--max-turns` is played
- **THEN** `ended` has reason `error_max_turns`

#### Scenario: A line it does not know

- **WHEN** the stream holds a line of an unknown type, and a line that is not JSON
- **THEN** the first gives no event and the second gives `progress`

### Requirement: The command harness reports its output

`Command` SHALL run its argv in the run's folder with the prompt on stdin, emit `started`, each output line as
`progress` with its stream, and `ended` with the exit code. A non-zero exit SHALL be in the end, not an error.

#### Scenario: A failing command

- **WHEN** a command prints `one` on stdout and `two` on stderr and exits 3
- **THEN** the events are `started`, then `progress` `one` (out) and `progress` `two` (err) in either order, and `ended`
  with exit code 3, and the harness returns an end with exit code 3

#### Scenario: A program that does not exist

- **WHEN** the argv names a program that cannot start
- **THEN** the harness emits nothing and returns an error

### Requirement: A harness stops its program's whole group

A harness SHALL run its program in a process group of its own and SHALL kill that group when the run ends, is dropped,
or fails, so no process the program started outlives the run.

#### Scenario: A failed emit

- **WHEN** a command runs `sh -c "echo first; sleep 30"` and the sink fails on the first line
- **THEN** the harness returns the error, and neither `sh` nor `sleep` runs a moment later

#### Scenario: A background process after a normal exit

- **WHEN** a command starts `sleep 30 >/dev/null 2>&1 &` and exits 0
- **THEN** the run ends with exit code 0, and the `sleep` no longer runs

#### Scenario: A program that reads stdin after its output

- **WHEN** a command closes its stdout and stderr, then reads all of stdin into a file and exits
- **THEN** the file holds the whole prompt, and the run ends

#### Scenario: A dropped run

- **WHEN** the future of a run whose program started a child is dropped
- **THEN** the program and its child no longer run

### Requirement: A Claude Code run's usage covers the whole run

The `usage` event of a Claude Code run, and the usage of its end, SHALL take their token counts from the sum over the
result's `modelUsage`, which covers every request of the run, the side requests included, when it is an object with
at least one model, and from the result's `usage` otherwise; the cost stays the result's `total_cost_usd`.

#### Scenario: A run with a side request

- **WHEN** the result's `usage` counts 443 output tokens, and its `modelUsage` counts 443 for one model and 353 for
  another
- **THEN** the `usage` event and the end count 796 output tokens, and each other kind summed the same way

#### Scenario: One model past its main loop

- **WHEN** the result's `usage` counts 443 output tokens, and its `modelUsage` counts 796 for its one model
- **THEN** the `usage` event and the end count 796 output tokens

#### Scenario: A result without modelUsage

- **WHEN** the result has `usage`, and its `modelUsage` is absent, `null` or `{}`
- **THEN** the `usage` event counts the result's `usage`, as before

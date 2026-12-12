# sandbox-mcp Specification

## Purpose
The agent container's built-in tools (`cicada-sandbox mcp`, ADR 0097, part 6): a local MCP server for Claude Code
with `submit_result`, which checks the answer against the run's schema at once, `report_progress` and `add_artifact`.

## Requirements

### Requirement: The sandbox has a local MCP server

`cicada-sandbox mcp` SHALL serve MCP over stdio with `initialize`, `ping`, `tools/list` and `tools/call`, and list the
tools `submit_result`, `report_progress` and `add_artifact`. A request with another method SHALL get `-32601`, an
unknown tool `-32602`, a line that is not JSON `-32700`, and a notification no answer.

#### Scenario: A client starts a session

- **WHEN** a client sends `initialize` with protocol version `2025-06-18`, then `tools/list`
- **THEN** the server answers with that version, and lists the three tools with their input schemas

#### Scenario: A notification the server does not know

- **WHEN** the client sends `notifications/cancelled`
- **THEN** the server sends nothing and goes on

### Requirement: A result is checked when it is submitted

`submit_result` SHALL list the run's output schema under `result`, its definitions moved to the tool schema's root
`$defs` and its local `$ref`s following them, check
`result` against the run's schema, write a valid one to `/out/result.json`, and answer an invalid one with a tool error
naming its first 20 problems, writing nothing.

#### Scenario: An invalid then a valid result

- **WHEN** the agent submits a result without a required field, then one with it
- **THEN** the first call is a tool error naming the field and writes nothing, and the second writes the result

#### Scenario: A schema with definitions

- **WHEN** the output schema has `$defs/Step` and a `$ref` to it
- **THEN** the listed tool schema has `Step` in its root `$defs`, its `$ref` is `#/$defs/Step`, and a result with a
  step is accepted

### Requirement: An artifact comes from the work folder

`add_artifact` SHALL copy a regular file at or below `/work` to `/out/artifacts/<name>`, and refuse a path outside
`/work`, a bad name, a file over 10 MiB or a 101st artifact with a tool error.

#### Scenario: A path that leaves the work folder

- **WHEN** the agent asks for `/work/link`, a symlink to `/etc/passwd`
- **THEN** the call is a tool error, and nothing is copied

### Requirement: Progress reaches the event stream

On a `toolResult` without an error for a call of `mcp__cicada__report_progress`, the runner SHALL emit a `progress`
event with the call's message.

#### Scenario: A progress report

- **WHEN** Claude Code calls `report_progress` with `tests pass`
- **THEN** the run's events hold the tool call, its result, and then `progress` `tests pass`

#### Scenario: A refused report

- **WHEN** Claude Code calls `report_progress` with an empty message, and the server answers with a tool error
- **THEN** no `progress` event is emitted

### Requirement: The runner registers the server

For Claude Code the runner SHALL pass an MCP config with the server `cicada` and `--strict-mcp-config`.

#### Scenario: The arguments

- **WHEN** the runner starts Claude Code
- **THEN** its arguments hold `--mcp-config` with the server `cicada` running `cicada-sandbox mcp`, and
  `--strict-mcp-config`

### Requirement: Bounded answers of the built-in tools

A refused `submit_result` SHALL return each problem cut at 1 KiB, and a request line too deep to parse SHALL be
answered with its `id` when a flat scan finds one.

#### Scenario: A large wrong value

- **WHEN** `submit_result` gets a 1 MiB string where the schema wants a number
- **THEN** its problem is at most 1 KiB

#### Scenario: A request nested too deep

- **WHEN** a `tools/call` line nests its arguments 200 levels deep, with an `"id": 3` inside them, before its
  top-level `"id": 7`
- **THEN** the server answers `-32700` with `id` 7

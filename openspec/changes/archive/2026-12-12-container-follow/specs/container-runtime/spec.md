## ADDED Requirements

### Requirement: A log can be followed

`follow_logs(name, cursor)` SHALL return a stream of the log lines after `cursor` (from the first line for none), each
with the cursor `logs_since` would give after it, then each new line as it is written, ending after the last line of
a container that ended or was removed, and at once for a created one. A container missing at the call SHALL fail it
with `Conflict`; an unreadable log SHALL give `Unsupported` as the first item. The default SHALL fail with
`Unsupported`.

#### Scenario: Following a running container

- **WHEN** a container wrote 3 lines, `follow_logs` is called from no cursor, and the container writes 2 more and ends
- **THEN** the stream gives the 5 lines in log order, each with its `next`, and then ends

#### Scenario: Going on from a kept cursor

- **WHEN** a follower kept the `next` of the third line, and calls `follow_logs` with it
- **THEN** the stream starts at the fourth line, and `logs_since` with the same cursor gives the same first lines

#### Scenario: A missing and a created container

- **WHEN** `follow_logs` is called for a missing container, and for a created one
- **THEN** the missing one fails with `Conflict`, and the created one's stream ends without lines

#### Scenario: A container removed during the follow

- **WHEN** a running container is removed while a host follows it
- **THEN** the stream gives the lines written before and ends

#### Scenario: A log that can never be read

- **WHEN** `follow_logs` is called for a container whose log the runtime can never read
- **THEN** the stream's first item is an `Unsupported` error, and the stream ends

#### Scenario: A runtime without it

- **WHEN** a runtime that does not implement `follow_logs` is asked to follow
- **THEN** the call fails with `Unsupported`

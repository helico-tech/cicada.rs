## ADDED Requirements

### Requirement: A follow reads Docker's log stream

`DockerRuntime::follow_logs` SHALL read Docker's log with follow and timestamps from the cursor's second, skip the
lines the cursor counts, and keep the read open without a client request timeout until Docker ends it or the stream is
dropped.

#### Scenario: A long follow

- **WHEN** a container writes a line, is silent for a few seconds, writes another and ends, while a host follows it
- **THEN** the stream gives each line as it is written, and ends after the last

#### Scenario: A log driver without reads

- **WHEN** a container with Docker's log driver `none` is followed
- **THEN** the stream's first item fails with `Unsupported`

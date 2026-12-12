## ADDED Requirements

### Requirement: A follow keeps ending after its end

A stream from `follow_logs` SHALL return its end again when read after it ended, on every runtime, and SHALL NOT
panic.

#### Scenario: Reading an ended follow again

- **WHEN** a host reads a follow to its end and reads it once more
- **THEN** the second read returns the end, on Docker and on the fake

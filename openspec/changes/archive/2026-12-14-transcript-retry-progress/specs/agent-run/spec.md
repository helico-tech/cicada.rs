## ADDED Requirements

### Requirement: Transcript retry limits cover the whole read attempt

The reader SHALL keep consecutive failures across successful preliminary lookups. Reading new
stored or followed lines or completing a stored-only poll SHALL reset the count. The sixth
consecutive failure SHALL release any follow slot and end the stream with the error.

#### Scenario: An ended run has no file and its log is unavailable

- **WHEN** the file is absent on every check and the fallback log fails five times then answers
- **THEN** the reader waits 1, 2, 4, 8 and 16 seconds and delivers the log once
- **AND** if the sixth read fails instead the reader ends with that error and HTTP gives failed without end

#### Scenario: The initial follow cannot open

- **WHEN** the log cursor succeeds but the initial follow fails six times with DaemonUnavailable with no intervening lines
- **THEN** the sixth failure ends the stream and frees its slot even if the viewer retains the stream

#### Scenario: The reader advances during recovery

- **WHEN** a followed or stored line advances the cursor between two sets of five retryable failures
- **THEN** the next failure after the line waits one second and both sets can recover without duplicating events

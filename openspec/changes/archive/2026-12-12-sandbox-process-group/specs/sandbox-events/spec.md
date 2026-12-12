## ADDED Requirements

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

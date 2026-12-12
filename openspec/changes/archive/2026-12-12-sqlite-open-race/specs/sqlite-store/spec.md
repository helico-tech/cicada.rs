## ADDED Requirements

### Requirement: Opens of a new file at once all succeed

Opening a SQLite store SHALL retry the whole open when a step is busy, until the busy timeout has passed since the
open began, so that opens of the same new file at the same moment all succeed.

#### Scenario: Many opens of a new file

- **WHEN** 8 opens of the same new file start at once, for each of many files
- **THEN** every open succeeds and each file holds the current schema version

#### Scenario: Still busy

- **WHEN** another connection holds the file's write lock for longer than the busy timeout
- **THEN** the open starts no new try after the busy timeout and fails with `Unavailable`

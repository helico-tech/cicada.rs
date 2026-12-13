## ADDED Requirements

### Requirement: Stored files can be copied in

The container actor SHALL read each of a job's stored inputs from its output store and write it into the container with
the other inputs before start; a file the store does not hold, or an actor without a store, SHALL end the container
`notStarted`.

#### Scenario: A stored file is gone

- **WHEN** a job names a stored file that the store no longer holds
- **THEN** the container ends `failed` with the kind `notStarted`, naming the file

#### Scenario: A stored file of another size

- **WHEN** a stored file's size in the store differs from the size the job names
- **THEN** the container ends `failed` with the kind `notStarted`, naming the file and both sizes, and creates nothing

#### Scenario: No store

- **WHEN** a job names a stored file and the container actor has no output store
- **THEN** the container ends `failed` with the kind `notStarted`, saying it has no store

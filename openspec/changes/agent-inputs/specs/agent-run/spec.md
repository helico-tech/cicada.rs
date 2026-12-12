## ADDED Requirements

### Requirement: A run reads only its author's earlier outputs

A run SHALL record its author under its outputs' key before its container starts, and SHALL start with a stored input
only when the referenced key records the same author, lists the file, and the stored inputs fit `inputBytes`; the file
SHALL be copied to `/in/<name>` before the program starts.

#### Scenario: One run feeds the next

- **WHEN** a run of author A writes `/out/result.json` and a second run of A names it as the stored input `prev.json`
- **THEN** the second run's program reads the file at `/in/prev.json`

#### Scenario: Another author's outputs

- **WHEN** author B names the outputs of a run of author A
- **THEN** the run is refused with `input.owner` and no container is made

#### Scenario: Too large

- **WHEN** the stored inputs add up to more than the run's `inputBytes`
- **THEN** the run is refused with `input.size`

#### Scenario: The store cannot answer

- **WHEN** the output store fails while the run checks its stored inputs
- **THEN** the run ends `notStarted` with the reason `inputUnavailable`

## ADDED Requirements

### Requirement: A run that asks gives back its changes

A run that asks for changes SHALL copy its `/out` with `maxBytes` plus 64 KiB of room beyond `outputBytes` and two
more entries, and SHALL answer the runner's `changes` in its `RunEnd` only from an end it trusts: the container
exited, the end matched its exit, and the run ended `completed`, `invalidOutput`, or `failed` with the reason
`programFailed`.

#### Scenario: The changes in the answer

- **WHEN** a run that asked for changes completes with `changes` in its `end.json`
- **THEN** its `RunEnd` holds them, with a patch the output store does not hold reported `lost`

#### Scenario: A forged record

- **WHEN** the agent writes an `end.json` with `changes` and the run is stopped
- **THEN** the run's `RunEnd` has no `changes`

#### Scenario: Room for the patch

- **WHEN** a run that asked for changes fills `outputBytes` and the entry limit with its own files and writes a patch
  under `maxBytes`
- **THEN** the patch and `end.json` are both copied into the output store

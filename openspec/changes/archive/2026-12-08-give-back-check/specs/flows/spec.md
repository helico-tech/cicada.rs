## MODIFIED Requirements

### Requirement: A cleanup gives back what the main code took

`Cleanup::give_back(id)` SHALL decide from the main journal alone: nothing with no main entry `id`; a main entry
`id` that is no request to a permit or placement pool SHALL fail the turn for good, with or without a main
`{id}:release`; for a pool request, nothing with a main `{id}:release`, and `Release` with the answer's ID after a main
`granted`. When no closed main wait names the request it SHALL send `Cancel` with the request's message id under
`{id}:cancel`, wait under `{id}:wait`, and send `Release` under `{id}:release` if that wait got `granted`. After
`refused`, `cancelled` or `gone` it SHALL send nothing.

#### Scenario: Cancelled while queued

- **WHEN** a run whose permit request waits in the queue is cancelled, and its cleanup calls `give_back`
- **THEN** the request leaves the queue, the cleanup's wait ends with `cancelled`, and nothing is released

#### Scenario: The grant crossed the cancel

- **WHEN** the request is granted before the cleanup's `Cancel` reaches the pool
- **THEN** the cleanup's wait ends with `granted`, and `give_back` releases that grant

#### Scenario: Held when cancelled

- **WHEN** a run that holds a place is cancelled, and its cleanup calls `give_back`
- **THEN** the place is released, and no `Cancel` is sent

#### Scenario: Released already

- **WHEN** the main code released its permit before the run was cancelled
- **THEN** `give_back` sends nothing

#### Scenario: Cancelled before the take

- **WHEN** a run is cancelled before it reached `take_permit`
- **THEN** `give_back` sends nothing

#### Scenario: A gone place

- **WHEN** `take_place` returned `gone`, and the run is then cancelled
- **THEN** `give_back` sends nothing

#### Scenario: Not a take, with or without a release

- **WHEN** the main journal holds a step `permit`, with or without an entry `permit:release`, and the cleanup calls
  `give_back("permit")`
- **THEN** the turn fails for good, and nothing is sent to a pool

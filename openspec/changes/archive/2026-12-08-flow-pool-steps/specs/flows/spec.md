## ADDED Requirements

### Requirement: A flow takes a permit or a place in one call

`Step::take_permit(id, pool)` and `Step::take_place(id, pool, needs)` SHALL save a request with `AcquireWithReply` or
`AskWithReply` under `id` and a wait without a deadline under `{id}:wait`, and SHALL return the pool's one answer as
is. The request ID or holder id SHALL be the id of the request's message. An `id` over 92 characters SHALL fail the
turn for good, and bad needs SHALL return a permanent error, both before anything is sent.

#### Scenario: Granted at once

- **WHEN** a flow calls `take_permit` on a pool with room
- **THEN** it returns `granted` with the grant number after one wait
- **AND** the pool's holder has the id of the request's message as its request

#### Scenario: The queue is full

- **WHEN** a flow calls `take_permit` and the pool's queue holds `maxWaiting` requests
- **THEN** it returns `refused`, and the pool records nothing

#### Scenario: A place

- **WHEN** a flow calls `take_place` with needs that a live node with a free place has
- **THEN** it returns `granted` with the grant number and the node

#### Scenario: A new life of a run

- **WHEN** a run that took a permit is deleted, created again at the same address, and takes a permit again
- **THEN** the new request ID differs from the old one

#### Scenario: Bad input

- **WHEN** a flow calls `take_place` with 33 needs, or `take_permit` with an `id` of 93 characters
- **THEN** nothing is sent to the pool; the first ends the main code as failed, the second fails the turn for good

### Requirement: A flow gives back what it took

`Step::release(id)` SHALL send `Release` with the ID and grant of the answer to the pool under `{id}:release` when
the `take_*` step `id` got `granted`, and SHALL save nothing otherwise. It SHALL decide from the journal alone. An
`id` without a request to a permit or placement pool and its closed wait `{id}:wait` SHALL fail the turn for good.

#### Scenario: Released after a grant

- **WHEN** a flow that took the only permit calls `release`, and another run waits
- **THEN** the permit is freed and the waiting run is granted

#### Scenario: Nothing to release

- **WHEN** a flow calls `release` after `take_place` returned `refused`
- **THEN** nothing is sent and no entry is saved

#### Scenario: No take

- **WHEN** a flow calls `release` with an `id` it never took
- **THEN** the turn fails for good

### Requirement: A cleanup gives back what the main code took

`Cleanup::give_back(id)` SHALL decide from the main journal alone: nothing with no main request `id` or a main
`{id}:release`; `Release` with the answer's ID after a main `granted`. When no closed main wait names the request it
SHALL send `Cancel` with the request's message id under `{id}:cancel`, wait under `{id}:wait`, and send `Release`
under `{id}:release` if that wait got `granted`. After `refused`, `cancelled` or `gone` it SHALL send nothing.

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

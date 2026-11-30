## ADDED Requirements

### Requirement: A flow starts a container with a reply route

`ContainerMsg::StartWithReply { reply }`, with `reply` a `ReplyTo<ContainerEnd>`, SHALL act as `Start` with the route
as the end's target: the state SHALL save it in `reply`, and the commit that records the end SHALL send the end through
it with `ReplyTo::send`. A send the registry refuses SHALL be saved as `undelivered`. No progress SHALL be read or sent
for a route. A state with both `target` and `reply` SHALL not decode.

#### Scenario: A flow waits for its container

- **WHEN** a flow requests a child container with `Step::request` and `StartWithReply`, and the container exits with
  code 0 and logs `done`
- **THEN** the flow's wait returns the end `exited` with code 0 and logs `done`

#### Scenario: The reply after the collection

- **WHEN** an actor with an `OutputStore` ends a container whose `StartWithReply` named a route
- **THEN** the end goes through the route once, when the collection finishes, with `outputs`

#### Scenario: Stop before the request

- **WHEN** an actor gets `Stop` and then `StartWithReply`
- **THEN** no container is created and the flow's wait returns the end `stopped`

#### Scenario: A route to an unregistered type

- **WHEN** the route names a run whose type is not registered, and the container exits and then gets `Remove`
- **THEN** the end is saved as undelivered with the reason, no poll fails, and the container is removed

#### Scenario: A state with two callers

- **WHEN** a state holds both a `target` and a `reply`
- **THEN** decoding it fails, and a state without `reply` decodes with none

### Requirement: A container with a reply route has one caller

The first `StartWithReply` SHALL save its route. The same route again SHALL only re-arm, and on an ended container
SHALL send the saved end through it again. A `StartWithReply` with another route or on a container whose first `Start`
named a target, and a `Start` on a container with a route, SHALL fail for good and change nothing.

#### Scenario: The same route on a running container

- **WHEN** a running container whose `StartWithReply` named a route gets the same route again
- **THEN** only its poll is re-armed: the state keeps the route and nothing is sent

#### Scenario: A late request

- **WHEN** a container whose `StartWithReply` named a route has ended, and the same route comes again
- **THEN** the saved end is sent through it again, and the run keeps its first reply

#### Scenario: A second caller

- **WHEN** a container has a route, and gets a `StartWithReply` with another route, or a `Start` with a target
- **THEN** each message fails for good and the state keeps the first route

#### Scenario: A route after a target

- **WHEN** a container whose first `Start` named a target gets a `StartWithReply`
- **THEN** the message fails for good and the end goes to the target only

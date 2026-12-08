## ADDED Requirements

### Requirement: An actor starts a child flow with itself as the caller

`FlowRun::start_child_in(turn, input)` SHALL buffer a child create of the run with its initial state and a
`FlowMsg::Start` whose route is the turn's actor without a correlation id, both committed with the turn, and SHALL
return the id of the `Start`. Repeating it SHALL keep the run's state and route.

#### Scenario: Started and answered

- **WHEN** an actor calls `start_child_in` and the run ends done
- **THEN** the run is a child of the actor, and the actor receives `FlowDone` with the run's address and output

#### Scenario: Deleted with its parent

- **WHEN** the actor is deleted while the run runs
- **THEN** the run is deleted too

### Requirement: A cleanup cancels a child flow and waits for its end

`Cleanup::cancel_flow::<O>(id, timeout)` SHALL return `None`, sending nothing, with no main request `id`, and
the outcome, sending nothing, when `main_reply` is `Replied`. When it is `Open` it SHALL send `FlowMsg::Cancel` to
the target under `{id}:cancel` and wait with `timeout` under `{id}:wait`; when `Closed`, send it and return
`TimedOut`. A request that did not create a child, or an `id` over 93 characters, SHALL fail the turn for good.

#### Scenario: A running child

- **WHEN** a run is cancelled while the child it started with `request_flow` runs, and its cleanup calls `cancel_flow`
- **THEN** the child is cancelled, and `cancel_flow` returns `Received` with `FlowCancelled` and the child's address

#### Scenario: A slow child

- **WHEN** the child's cleanup does not end within `timeout`
- **THEN** `cancel_flow` returns `TimedOut`, and the child goes on

#### Scenario: The main code saw the end

- **WHEN** the main code's wait got the child's `FlowDone` before the run was cancelled
- **THEN** `cancel_flow` returns `Received` with that outcome, and sends nothing

#### Scenario: A first wait's loser that ended early

- **WHEN** the child's outcome came before the main code's first wait closed with another request
- **THEN** `cancel_flow` returns `Received` with that outcome, and sends nothing

#### Scenario: No child

- **WHEN** the run is cancelled before its `request_flow` committed
- **THEN** `cancel_flow` returns `None`, and sends nothing

#### Scenario: Not a child

- **WHEN** the main request created its run with `Target::create`, or named one that existed
- **THEN** `cancel_flow` fails the turn for good, and sends nothing

#### Scenario: The main wait timed out

- **WHEN** the main code's `wait_timeout` on the child timed out before the run was cancelled
- **THEN** `cancel_flow` sends `Cancel` to the child and returns `TimedOut` without a wait

### Requirement: An outcome names its run

`FlowOutcome::run` SHALL return the run's address of every variant, with no change to the outcome's wire format.

#### Scenario: Each end

- **WHEN** `FlowDone`, `FlowCancelled` and `FlowFailed` outcomes of the run `verify/v1` are read
- **THEN** `run()` returns `verify/v1` for each

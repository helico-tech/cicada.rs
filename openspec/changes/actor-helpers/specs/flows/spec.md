## ADDED Requirements

### Requirement: A flow knows its run

`Step::address` SHALL return the run's address, in main code and in a cleanup.

#### Scenario: The run's address

- **WHEN** a flow's main code and its cleanup read `step.address()`
- **THEN** both get the run's address

### Requirement: A run starts with one typed call

`FlowRun::<F>::initial` SHALL build the initial state typed by the flow. `FlowRun::start` and `FlowRun::start_in`
SHALL create the run with it and send `Continue`, and SHALL be safe to repeat.

#### Scenario: Started twice

- **WHEN** a caller calls `run.start(api, input)` twice
- **THEN** the run is created once, runs once to its end, and the second call reports that it existed

### Requirement: A run's state gives its outcome

`FlowState::outcome` SHALL return `None` for a running or cancelling run, and for an ended run the outcome its reply
carries.

#### Scenario: Each end

- **WHEN** runs end done, failed and cancelled
- **THEN** `outcome(run)` of each state equals the outcome sent to a reply route of that run

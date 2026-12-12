## ADDED Requirements

### Requirement: An ended run removes itself after its keep

A flow SHALL have `keep(&self) -> Option<Duration>`, `None` by default. With a keep, the turn that sends an ended run's
outcome, or the turn that ends a run without a route, SHALL send the run a `FlowMsg::Remove` at the turn's time plus
the keep and save that instant as `removes_at`. A run whose route is a flow's, and a keep that ends after the last
instant, SHALL arm nothing.

#### Scenario: A done run is removed after its keep

- **WHEN** a flow with a keep of 30 days ends done and its actor caller gets the outcome
- **THEN** the run's `removes_at` is 30 days after that turn, and after 30 days the run and its children are gone
- **AND** the run's watchers get `Stopped`

#### Scenario: No keep keeps the run

- **WHEN** a flow without a keep ends
- **THEN** nothing is armed and the run stays

#### Scenario: A run a flow requested stays

- **WHEN** a parent flow requests a child run whose flow has a keep, and the child ends
- **THEN** the child arms nothing, and the parent's cleanup can still send it `Cancel`
- **AND** the child is deleted with its parent

#### Scenario: Children go with the run

- **WHEN** a run with a keep ends while a child of it still works, and the keep passes
- **THEN** the child is deleted with the run, without its cleanup

### Requirement: Remove acts only when it is due

`FlowMsg::Remove` SHALL stop the run with its descendants only when `removes_at` is set and the turn's time is at or
after it; otherwise it SHALL change nothing. A removal that was lost SHALL leave the run until it is deleted.

#### Scenario: A Remove sent by hand

- **WHEN** a host sends `Remove` to a running run, or to an ended run without `removes_at`
- **THEN** the run and its state do not change, and an outcome still to be sent is still sent

#### Scenario: A purged removal

- **WHEN** an operator purges an ended run's pending `Remove`
- **THEN** the run stays with its `removes_at`, until it is deleted

#### Scenario: The keep changes later

- **WHEN** a run armed its removal with a keep of 30 days, and the host's keep becomes 7 days
- **THEN** the run is removed 30 days after its end

## MODIFIED Requirements

### Requirement: Run state has a stable journal representation

FlowState SHALL contain input, journal, status, armed, replies, cleanup, output, failure and removes_at. Defaults SHALL
be empty journals/lists, running, null armed and no output, failure or removal time. The contract SHALL include step/sleep/send/wait entries,
each with an optional `at` (ADR 0093), and running/cancelling/done/cancelled/failed status (ADR 0044, ADR 0080).
FlowMsg and reply values follow "Flow messages and reply values keep their wire rules".

#### Scenario: Literal progress state

- **WHEN** a run has saved a unit step
- **THEN** its journal can contain `{"kind":"step","id":"notify","result":null}`
- **AND** it round-trips under the same schema that accepts `{"kind":"sleep","id":"wait","until":"2026-11-14T00:00:00Z"}`
  and `{"kind":"step","id":"notify","result":null,"at":"2026-12-08T10:00:00Z"}`

#### Scenario: Old supported progress

- **WHEN** a supported previous-release step/sleep state omits replies and cleanup
- **THEN** it decodes with empty new lists and its ordinary steps/sleeps can replay
- **AND** existing historical reads are not subjected to a newly added result-depth check

#### Scenario: Journal wire forms

- **WHEN** an entry is encoded
- **THEN** every kind holds `at` when it has a time and omits it otherwise; step and sleep otherwise keep their
  shapes, and send contains id, to, message, create and reply
- **AND** create is null/independent/child with default null, and reply defaults false
- **AND** wait contains id, requests, mode, until, outcome and received, with required all/first mode,
  null default deadline/outcome and empty default received; outcome is null/received/timedOut

#### Scenario: Required nullable values

- **WHEN** Reply.value or a stored reply value is null
- **THEN** it is accepted as present data
- **WHEN** the value field is absent
- **THEN** typed decoding refuses it and the generated schema describes it as required

#### Scenario: Schema bounds

- **WHEN** a host inspects a regenerated flow contract
- **THEN** each journal allows at most 1000 entries, replies at most 2000, wait requests 1 through 100 and received at most 100
- **AND** entry ids retain their existing pattern/length, statuses/enums have the documented names and cross-field
  validation is documented as a typed check rather than a JSON Schema promise

#### Scenario: An upgrade

- **WHEN** a flow type is registered with its contract of an earlier release, with base version 0, and a host of this
  release starts with the same type name
- **THEN** its contract replaces the registration, and the states saved by that release decode and run on

### Requirement: Completed and stalled runs use ordinary controls

Main completion SHALL set status done and armed null; done, cancelled and failed runs SHALL ignore Continue and remain
until deletion, or until their removal when the flow has a keep. Cancelling a pending continuation message, purging it, or its failing for good for any cause other than
the flow code's error SHALL leave saved progress available; another public Continue SHALL recover a running or cancelling run in
its active phase, resetting attempts by arming a fresh message. Ordinary watches, pause, resume, delete and claim-limit
semantics SHALL apply. The runner SHALL install no watch of its own.

#### Scenario: Completed run

- **WHEN** a completed run receives Continue again
- **THEN** no closure or continuation runs and its saved results remain readable

#### Scenario: Stalled continuation

- **WHEN** a running or cancelling run's armed message is cancelled, purged, or fails terminally through a refusal, a
  killed turn or a panic, then a public Continue is sent
- **THEN** a fresh armed message resumes the active phase from its saved progress using the flow's policy

#### Scenario: Out of retries

- **WHEN** an armed step exhausts its retries
- **THEN** the last attempt's turn commits the run as failed instead of failing, its message does not end failed, and
  earlier saved entries remain

#### Scenario: Failed run

- **WHEN** a run ended failed and the host sends Continue
- **THEN** no flow code runs, its status and reason stay, and a new job requires a new run key while the run exists

#### Scenario: Cancelled flow differs from a cancelled message

- **WHEN** successful cleanup has committed cancelled status and the host sends Continue
- **THEN** normal work does not resume and the retained journal remains readable
- **AND** a new job requires a new run key while the run exists

### Requirement: A run starts with one typed call

`FlowRun::<F>::initial` SHALL build the initial state typed by the flow. `FlowRun::start` and `FlowRun::start_in`
SHALL create the run with it and send `Continue`, and SHALL be safe to repeat while the run exists. After a run's
removal, a start with its key SHALL create a new run.

#### Scenario: Started twice

- **WHEN** a caller calls `run.start(api, input)` twice
- **THEN** the run is created once, runs once to its end, and the second call reports that it existed

#### Scenario: Started again after the removal

- **WHEN** a run with a keep was removed, and a caller calls `run.start(api, input)` with its key
- **THEN** a new run is created and runs from its first step

### Requirement: The mark is part of every flow's contract

`FlowState` SHALL hold `rerun`, written only when true; a state saved without it SHALL read as false. The field SHALL
be in the state schema, so every flow type's contract hash changes and strict hash equality keeps hosts and workers
with the old contract from running a flow type next to ones with the new.

#### Scenario: An old state

- **WHEN** a state saved by an earlier release, without `rerun`, is read
- **THEN** it decodes with `rerun` false, and a state with `rerun` false is written without the field

#### Scenario: An upgrade

- **WHEN** a flow type is registered with an earlier release's contract at a lower base version, and a host of this
  release starts with the same type name
- **THEN** its contract replaces the registration, and a node with the old contract claims no more turns of the type,
  so old and new code never run the type together

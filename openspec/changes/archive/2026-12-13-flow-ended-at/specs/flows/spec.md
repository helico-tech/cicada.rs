## ADDED Requirements

### Requirement: An ended run records its end

A flow run SHALL record the store time of the turn that ended it as `endedAt`, once, and the state check SHALL refuse
`endedAt` on a run that has not ended.

#### Scenario: A run that ends

- **WHEN** a run is done, cancelled or failed
- **THEN** its state holds `endedAt`, the time of that turn, and a later turn does not change it

#### Scenario: A run that ended before

- **WHEN** a run ended by an earlier release is read, its last turn on an older node during the upgrade included
- **THEN** it has no `endedAt` and the state check accepts it

#### Scenario: A running run with an end

- **WHEN** a state says `running` and holds `endedAt`
- **THEN** the state check refuses it

#### Scenario: An upgrade from base version 1

- **WHEN** a node of this version starts on a store whose flow type was registered with base version 1
- **THEN** it replaces the registration and reads the saved runs

## MODIFIED Requirements

### Requirement: Run state has a stable journal representation

FlowState SHALL contain input, journal, status, armed, replies, cleanup, output, failure, removes_at and ended_at.
Defaults SHALL be empty journals/lists, running, null armed and no output, failure, removal time or end time. The contract SHALL include step/sleep/send/wait entries,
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

- **WHEN** a flow type is registered with its contract of an earlier release, with base version 0 or 1, and a host of this
  release starts with the same type name
- **THEN** its contract replaces the registration, and the states saved by that release decode and run on

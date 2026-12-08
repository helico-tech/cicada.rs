## ADDED Requirements

### Requirement: A journal entry keeps the time of its turn

Each new entry of either journal SHALL hold `at`, the store time at the claim of the turn that saves it. A turn that
closes an open wait SHALL set that wait's `at` to its own claim time. An entry without `at` SHALL read as having no
time, and `at` SHALL be written only when set. Replay and the state checks SHALL NOT read `at`.

#### Scenario: A new step

- **WHEN** a step's result commits in a turn claimed at time T
- **THEN** its entry has `at` T

#### Scenario: A new sleep

- **WHEN** a sleep of 60 seconds is saved in a turn claimed at T
- **THEN** its entry has `at` T and `until` T plus 60 seconds

#### Scenario: A wait closed by a reply

- **WHEN** a wait saved open at T1 is closed by a reply whose turn is claimed at T2
- **THEN** its entry has `at` T2

#### Scenario: A wait that times out

- **WHEN** a wait with a deadline is closed timed out by a `Continue` claimed at T2
- **THEN** its entry has `at` T2, at or after its `until`

#### Scenario: A continuation before the deadline

- **WHEN** a `Continue` runs before an open wait's deadline
- **THEN** nothing is saved and the wait keeps its `at`

#### Scenario: The cleanup

- **WHEN** a cancelling run saves a cleanup entry, and a reply closes a cleanup wait
- **THEN** each has the time of its turn, and the interrupted main wait keeps its own

#### Scenario: An old journal

- **WHEN** a state saved by an earlier release, without `at`, is read and saved again
- **THEN** it decodes, its entries have no time, and they are written without `at`
- **AND** an old open wait closed after the upgrade gets the time of the closing turn

### Requirement: A run's state gives an entry's time

`FlowState::at(id)` SHALL return the `at` of the main journal's entry `id`, of any kind. It SHALL return `None` when
the main journal holds no entry of that id, or that entry has no time.

#### Scenario: A saved request

- **WHEN** a run saved the request `permit` in a turn claimed at T
- **THEN** `at("permit")` is T

#### Scenario: No time

- **WHEN** the main journal holds no entry `place`, or holds one saved by an earlier release
- **THEN** `at("place")` is `None`

### Requirement: A run's state gives the reply a wait selected

`FlowState::selected_reply::<T>(id)` SHALL return the kept reply to the main request `id`, decoded as a `T`, once a
closed wait of either journal selected it, and an error when it does not decode as a `T`. It SHALL return `None` for
an id that names no request of the main journal, and while no closed wait selected that request.

#### Scenario: A selected reply

- **WHEN** the wait on the request `permit` closes with its reply
- **THEN** `selected_reply::<PermitNotice>("permit")` gives that reply

#### Scenario: A reply not selected yet

- **WHEN** the run keeps a reply to `permit` and its wait is not saved yet, or is still open
- **THEN** `selected_reply::<PermitNotice>("permit")` is `None`

#### Scenario: A cleanup wait selects a main request

- **WHEN** a run is cancelled while its main wait on `permit` is open, and its cleanup's wait on `permit` closes with
  the answer `cancelled`
- **THEN** `selected_reply::<PermitNotice>("permit")` gives that answer

#### Scenario: A first wait

- **WHEN** a first wait over the requests `a` and `b` selects `b`, and the reply to `a` is kept later
- **THEN** `selected_reply("b")` gives the reply to `b` and `selected_reply("a")` is `None`

#### Scenario: No request or another type

- **WHEN** `id` names a step, or the selected reply does not decode as a `T`
- **THEN** the first gives `None` and the second gives an error

### Requirement: A run's state gives its open wait

`FlowState::open_wait()` SHALL return the last entry of the main journal while the run is running, or of the cleanup
journal while it is cancelling, when that entry is a wait without an outcome, with or without a deadline. It SHALL
return `None` otherwise, also for the interrupted main wait of a cancelling or ended run.

#### Scenario: A parked run

- **WHEN** a running run is parked in the wait `permitted`
- **THEN** `open_wait()` is that entry, and its `at` is when the wait was saved

#### Scenario: A wait with a deadline

- **WHEN** a running run waits in a wait with a deadline that has not come
- **THEN** `open_wait()` is that entry

#### Scenario: A cancelling run

- **WHEN** a run parked in a main wait is cancelled and its cleanup parks in a wait of its own
- **THEN** `open_wait()` is the cleanup's wait, not the main one

#### Scenario: No open wait

- **WHEN** the run's last entry is a closed wait or no wait, or the run has ended
- **THEN** `open_wait()` is `None`

### Requirement: Flow messages and reply values keep their wire rules

FlowMsg SHALL include Continue, Reply and Cancel. Reply.value and stored reply values SHALL be required but permit
null. Each later behavior SHALL be enabled separately without implying feature support.

#### Scenario: The messages

- **WHEN** a host inspects a flow contract
- **THEN** its messages include Continue, Reply and Cancel, and Reply.value is required and may be null

#### Scenario: A behavior enabled later

- **WHEN** a state decodes under a contract that a later release shares
- **THEN** that does not show the release runs every behavior the state can hold

## MODIFIED Requirements

### Requirement: Run state has a stable journal representation

FlowState SHALL contain input, journal, status, armed, replies, cleanup, output and failure. Defaults SHALL be empty
journals/lists, running, null armed and no output or failure. The contract SHALL include step/sleep/send/wait entries,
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

- **WHEN** a flow type is registered with its contract of an earlier release, and a host of this release starts with
  the same type name
- **THEN** its start fails with a contract conflict, although the states saved by that release still decode

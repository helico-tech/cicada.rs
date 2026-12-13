# flows Specification

## Purpose
A durable flow is async code written as plain steps: on each execution it replays the saved results of earlier
steps, runs at most one new step, and saves its result together with the message that continues the run.

## Requirements

### Requirement: A flow is hosted as an ordinary actor

Flow SHALL supply a host-chosen TYPE, a serializable/schema-described Input and Output, an async run method returning
Result<Output, HandlerError>, and retry() defaulting to the crate's shared policy. FlowActor<F> SHALL implement Actor
with FlowRun<F> as ref and FlowState<F::Input, F::Output> as state. Ordinary App hosting and explicit create-and-Continue SHALL suffice; no core hook is added.

#### Scenario: Host start

- **WHEN** a host registers FlowActor, creates a typed run with FlowState::new(input), and sends Continue
- **THEN** it starts using ordinary actor operations, also when create-and-send occur in one producer turn

### Requirement: The public step API uses ordinary futures and errors

Flow::run SHALL accept `&mut Step` and owned Input and return a Send future of Result<Output, HandlerError>. Step::run SHALL accept
an id and a Send FnOnce(String) returning a Send future of Result<T, HandlerError>, where T is Serialize,
DeserializeOwned and Send. The String SHALL be the external idempotency key. Step SHALL expose no Turn. A new send helper SHALL buffer actor effects with its journal entry through the runner.

#### Scenario: A typed external step

- **WHEN** a flow awaits a step closure that returns Result<String, HandlerError> and propagates it with `?`
- **THEN** it compiles with ordinary async code and receives a String when that result is replayed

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

### Requirement: Journal and status invariants are validated

Typed decoding SHALL enforce ADR 0044's per-journal id/count, timestamp, status and cross-reference rules. Each journal
SHALL allow at most 1000 unique valid ids, and send message ids SHALL be unique across both. Replies SHALL be unique
and reference reply-enabled sends. Unknown fields SHALL remain ignored. Supplied progress SHALL remain trusted claims,
not proof that external or actor effects occurred; typed validity SHALL NOT imply the release implements every feature.

#### Scenario: Invalid state

- **WHEN** a state has duplicate/invalid entry ids, an overfull journal/reply list, duplicate send ids or a time after MAX_INSTANT
- **THEN** typed decoding refuses it

#### Scenario: Separate phases

- **WHEN** an id occurs once in main and once in cleanup
- **THEN** it is not a duplicate across those namespaces
- **WHEN** running has cleanup, done has cleanup/armed/an open main wait, or cancelled has armed/an open cleanup wait
- **THEN** decoding refuses it
- **AND** cancelling/cancelled may retain an interrupted open main wait without rewriting that journal

#### Scenario: Restored progress

- **WHEN** a host creates structurally valid supported saved progress with running status and no armed message
- **THEN** public Continue can recover it and replay its saved results without redoing those effects

### Requirement: Saved steps replay in order

Each execution SHALL start with cursor zero. A saved Step call SHALL match the next journal entry's id and kind,
decode its result as T and advance without executing its closure. Duplicate call ids, mismatches or decode errors
SHALL fail permanently. A normal return with unconsumed saved entries SHALL fail permanently rather than mark done.

#### Scenario: Retry a later step

- **WHEN** two steps are committed and the third fails once
- **THEN** retry returns the first two saved results without running their closures and executes only the third again

#### Scenario: Changed replay

- **WHEN** flow code changes an expected id/kind, asks for a different result type, repeats an id, or returns Ok early
- **THEN** it fails permanently without committing new progress

### Requirement: One successful new step commits with the next continuation

The first unsaved call SHALL invoke its closure and encode its successful result. It SHALL suspend so the runner can
commit one new journal entry and one next armed Continue together. No second unsaved closure SHALL execute in that
turn. Appending beyond 1000 entries SHALL fail permanently. No saved progress SHALL commit when its turn fails.

#### Scenario: Two steps and completion

- **WHEN** a run executes two successful steps
- **THEN** separate execution turns commit each result and its next continuation
- **AND** a later replay consumes both results and marks the run done

#### Scenario: Lost progress before commit

- **WHEN** an external call succeeds but its turn is interrupted before committing
- **THEN** no result is saved, and a later attempt may call it again with the same idempotency key

#### Scenario: Step count limit

- **WHEN** a flow with 1000 saved entries asks for a new step
- **THEN** it fails permanently without invoking that new closure

### Requirement: The first latched outcome controls a returned flow

Step SHALL latch a new entry, the original error, or permanent validation error before returning private suspension.
Later Step calls SHALL invoke no closure. After Flow::run returns, the latch SHALL override its return. Without a latch,
an error SHALL fail normally and Ok SHALL complete only after consuming saved entries. The latch SHALL NOT preempt code.

#### Scenario: Swallowed suspension

- **WHEN** a flow catches the first new step's error, tries another step and returns Ok or another error
- **THEN** only the first closure ran and only its result and continuation commit

#### Scenario: Swallowed step failure

- **WHEN** a closure returns a transient or permanent HandlerError and flow code catches it and returns Ok
- **THEN** the original error still decides the turn: it fails the turn with its original retryability, or ends the run's
  main code as failed when it is permanent or on the last attempt, and no new progress commits

#### Scenario: Business error as data

- **WHEN** a step successfully returns a serializable Result<T, String> value containing Err
- **THEN** that business outcome is saved and can be used for branching on replay

#### Scenario: Misuse that never returns

- **WHEN** flow code swallows suspension then hangs or panics
- **THEN** ordinary core timeout/panic semantics apply and the latched new result does not commit

### Requirement: Abandoned step futures cannot commit or start another step

Before invoking an unsaved closure, Step SHALL set InProgress(id), retained through awaiting, encoding and validation.
Its replacement by New/Failed/Permanent SHALL contain no further await. A leftover InProgress after Flow::run returns
SHALL fail permanently regardless of its return, preserving journal and armed and sending no continuation.
Further Step calls SHALL invoke no closure. An unpolled future SHALL change nothing.

#### Scenario: External timeout of a step

- **WHEN** flow code times out Step::run while its closure awaits and then returns Ok or a transient error
- **THEN** the turn fails permanently naming the abandoned id, with no journal or continuation changes

#### Scenario: Select cancellation followed by another step

- **WHEN** select cancels a polled Step::run, then flow code calls another step
- **THEN** the second closure is not invoked and the returned flow fails permanently

#### Scenario: A timeout inside the closure

- **WHEN** the closure itself returns a transient timeout error
- **THEN** its original error follows the normal flow retry policy

#### Scenario: An unpolled future

- **WHEN** flow code creates and drops a Step::run future without polling it, then returns Ok after consuming saved entries
- **THEN** no closure is invoked and the flow completes normally

#### Scenario: A caught step panic

- **WHEN** user code catches a panic from closure invocation, its future, or result serialization and returns Ok
- **THEN** the InProgress marker makes the turn fail permanently with no progress

### Requirement: New result values are validated before saving

Results SHALL encode as JSON, including null, contain no NUL in strings/keys and have at most 61 nested containers.
Encoding/validation failure SHALL be permanent with no new entry or continuation committed. The implementation SHALL
use a bounded walk on the public JSON value, not private core APIs. Input SHALL remain subject to the core state limit.

#### Scenario: Result boundaries

- **WHEN** a step returns null or a value 61 containers deep
- **THEN** it can be saved and replayed
- **WHEN** it cannot serialize, contains NUL, or is 62 containers deep
- **THEN** it fails permanently with earlier committed entries unchanged

### Requirement: Public Continue normalizes starts and recovery

If running and the current message id is not armed, Continue SHALL cancel the old armed id if present, self-send a
new Continue due now with Flow::retry() and the incoming correlation id, and save its id without executing flow code.
Only the armed message SHALL execute flow code. Every subsequent self-Continue SHALL use Flow::retry() and preserve
correlation. An operation SHALL never cancel its current message id.

#### Scenario: Initial retry policy

- **WHEN** a host starts a run with a Continue that has no envelope retry policy
- **THEN** that turn arms a self-Continue, and the executing step turn has the flow's retry policy

#### Scenario: Multiple public pokes

- **WHEN** several public Continues are queued for the same running instance
- **THEN** each unarmed one replaces the armed continuation without running flow code
- **AND** only the currently armed message can make the next step's progress

#### Scenario: Retrying the armed execution

- **WHEN** an armed step fails transiently and its envelope policy retries
- **THEN** it keeps its id and replays normally, without a new normalization turn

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

### Requirement: Step keys and replay obligations are explicit

Each closure SHALL receive `<canonical run address>/<step id>` unchanged across attempts and recovery. Run keys SHALL
not be reused for different jobs, including after deletion. The guide SHALL state that external execution is at least
once, code outside steps replays and must be deterministic/free of external effects, and incompatible flow code needs
old runs drained or a new type name even if its schema hash did not change.

#### Scenario: Key stability and escaping

- **WHEN** a run key contains a slash and a step is retried or redriven
- **THEN** its canonical address percent-encodes that slash and the same final `/step-id` key is passed each time

#### Scenario: Reusing a deleted run address

- **WHEN** a host deletes and recreates the same run address
- **THEN** its steps receive the same external keys, and the guide warns against using that address for a different job

### Requirement: Flows have tested examples and pinned host contracts

The explicit steps.rs example SHALL remain. A sibling onboarding-flow example SHALL use the same external-services
interface and demonstrate typed creation, Continue, App hosting and recovery. Its contract SHALL be pinned in sample
service fixtures; a test-flow fixture SHALL pin the shared journal including Sleep. The guide SHALL show host contract
snapshots and ordinary state/result reads. No fixed built-in flow type name SHALL be added to the ready-made catalog.

#### Scenario: Reading a result

- **WHEN** a host calls FlowState::result<T>(id)
- **THEN** a Step result returns Some(decoded result), a bad requested T returns Some(error), and absent/Sleep returns None

### Requirement: Wait references are structurally valid before behavior is enabled

A wait SHALL reference unique earlier reply-enabled sends and be the only wait for each request in its journal.
An open wait SHALL be last. Cleanup MAY reference main requests not closed by a main wait. Cross-phase overlap SHALL
be permitted only between an interrupted open main wait and its cleanup wait while cancelling/cancelled. Other closed
wait reuse SHALL be refused. Stored reply ids SHALL be unique references to reply-enabled sends in either journal.

#### Scenario: Unknown or reused request

- **WHEN** a wait names an unknown/non-request/later send, repeats an id, follows an open wait, or reuses a request in its journal
- **THEN** decoding refuses the state

#### Scenario: Cleanup consumes an interrupted request

- **WHEN** the run is cancelling/cancelled, a main wait is still open and cleanup waits for one of its requests
- **THEN** the overlap is accepted, including after the cleanup wait closes
- **WHEN** the main wait was already closed
- **THEN** cleanup cannot wait on that request again

### Requirement: Saved wait outcomes have consistent reply selections

An open wait SHALL have empty received. A closed wait's received SHALL be a duplicate-free subset in request order,
with stored reply values. Received/all SHALL include every request and received/first exactly one. TimedOut SHALL
require a deadline; timedOut/all SHALL include a strict subset and timedOut/first none. These are structural rules;
this release SHALL execute single and joined all/first waits with or without a deadline in the active running or cancelling phase.

#### Scenario: Invalid outcome

- **WHEN** an open wait selects replies, a selected value is absent, selections are repeated/out of order, all/first
  cardinality is wrong, or timedOut has no deadline
- **THEN** typed decoding refuses the state

#### Scenario: Partial timeout and interrupted main wait

- **WHEN** an all wait with a deadline times out with a strict subset of stored replies in request order
- **THEN** its closed outcome is structurally valid
- **AND** a cleanup wait can record that outcome while its interrupted main wait remains open under cancelling/cancelled

### Requirement: A run ends with its output

`Flow` SHALL have an output type, and `run` SHALL return it. A done run SHALL keep the output in its state, checked like
a step's result but at most 60 levels deep; an output that fails the check SHALL be a refusal of the runner. The state SHALL hold an output only
when the run is done.

#### Scenario: A run with a result

- **WHEN** a flow's `run` returns `Ok(42)` after its last step
- **THEN** the run is done and its state holds the output `42`

#### Scenario: An output that cannot be saved

- **WHEN** a flow's `run` returns an output 61 containers deep
- **THEN** the turn fails for good, the run stays running, and a public `Continue` after a fix recovers it

### Requirement: The flow code's errors end a run as failed

The flow code's error (one `run` returns, or a step closure's error, even one the flow catches) SHALL end the main code
when it is permanent, when the message has no retry policy, or when `failures + 1` reaches its policy's attempts.
Earlier attempts SHALL fail the turn as before. The runner's refusals, failures while applying an entry, killed turns
and panics SHALL NOT end the main code.

#### Scenario: The last attempt

- **WHEN** a step fails with a transient error on every attempt of a `Continue` whose policy allows 3
- **THEN** the first two attempts fail the turn, the third marks the run cancelling with the step's error as reason, and
  after the default cleanup the run is `failed` with that reason

#### Scenario: A permanent error

- **WHEN** a step fails with a permanent error on the first attempt
- **THEN** that turn starts the cleanup, and the run ends `failed` once it succeeds

#### Scenario: A lost claim

- **WHEN** a `Continue` whose policy allows 3 attempts lost one claim and failed twice, and fails again
- **THEN** that third failure ends the main code, not the second

#### Scenario: A replay mismatch

- **WHEN** a deploy changed the flow so that replay finds another step at a saved id
- **THEN** the turn fails for good, the run stays running, and a public `Continue` after the fix recovers it

### Requirement: A failed main code runs the cleanup, then ends failed

The turn that ends the main code SHALL succeed: it SHALL keep the reason, mark the run cancelling and arm a cleanup
`Continue` with the flow's policy, as a `Cancel` does. When the cleanup succeeds, the run SHALL end `failed`, not
cancelled, with no armed `Continue`.

#### Scenario: A failed run frees its resources

- **WHEN** a flow that reserved a resource fails its main code for good, and its `on_cancel` releases the resource
- **THEN** the cleanup runs, releases it, and the run ends `failed` with the main code's reason

### Requirement: A failure reason can always be stored

The reason SHALL be the main code's error text, or `cleanup: ` and the cleanup's error text (after the main reason and
`; ` when both failed), with NUL replaced by U+FFFD and cut at 1,000 characters on a character boundary, ending in `…`
when cut. The state SHALL hold a reason only when the run failed, or is cancelling after its main code failed.

#### Scenario: A long reason with a NUL

- **WHEN** the last attempt fails with a 5,000-character error text that holds a NUL
- **THEN** the saved reason has 1,000 characters ending in `…`, and no NUL

### Requirement: A run can be started with a reply route

`FlowMsg::Start` SHALL carry a reply route; the run SHALL save the first one, and a later `Start` with another route
SHALL fail for good. On a running or cancelling run it SHALL then act as a host `Continue`. On an ended run without a
saved route it SHALL save the route and send the outcome in the same turn.

#### Scenario: A flow starts and awaits a child run

- **WHEN** a flow calls `request_flow` with a child target of a run whose output is `7`, and waits for it
- **THEN** the run is created and started in the caller's commit, and the wait returns `FlowDone` with output `7`

#### Scenario: A second caller

- **WHEN** a run has a saved route and a `Start` with another route arrives
- **THEN** that message fails for good and the saved route stays

#### Scenario: A late start

- **WHEN** a run is done without a route and a `Start` with an actor route arrives
- **THEN** that turn sends `FlowDone` with the saved output to the route

### Requirement: An ended run replies its outcome in a turn of its own

The turn that ends a run with a saved route SHALL arm a `Continue`. Any `Continue` that reaches an ended run whose
route has not been replied to SHALL send `FlowDone`, `FlowCancelled` or `FlowFailed` with the run's address through the
route, mark it replied and clear `armed`. A failed send SHALL leave the run ended. A run without a route SHALL send
nothing.

#### Scenario: An actor caller

- **WHEN** an actor starts a run with an actor route with correlation id `c1`, and the run fails its main code
- **THEN** after the cleanup the actor receives `FlowFailed` with the run and the reason, with correlation id `c1`

#### Scenario: A deleted caller

- **WHEN** an actor caller is deleted before its run ends
- **THEN** the run still ends, and only the outcome's message fails

#### Scenario: A lost outcome sent again

- **WHEN** an ended run's outcome `Continue` was purged before it ran, and a public `Continue` arrives
- **THEN** that turn sends the outcome and marks the route replied

### Requirement: A flow can tell a replay from a first run

`Step::replaying` SHALL be true while the execution has saved journal entries ahead of it, or after any helper of this
execution suspended it (a new entry, a sleep not over, a parked wait, a failed step, a misuse), and false otherwise, so
code guarded by `!step.replaying()` runs once per point of a run, at least once.

#### Scenario: Once per point

- **WHEN** a flow logs under `!step.replaying()` before its first step, between a step and a sleep, after a wait and
  at its end, and runs over several turns, the armed `Continue` delivered early during the sleep and a public
  `Continue` while parked included
- **THEN** each line is written once

#### Scenario: A retried turn

- **WHEN** a step closure fails once with a retryable error
- **THEN** the line before that step is written twice

#### Scenario: After a suspension

- **WHEN** a flow goes on in the same execution after the suspension of a new step, or of a sleep that is not over
  as the last entry
- **THEN** `replaying()` is true

### Requirement: A flow knows its run

`Step::address` SHALL return the run's address, in main code and in a cleanup.

#### Scenario: The run's address

- **WHEN** a flow's main code and its cleanup read `step.address()`
- **THEN** both get the run's address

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

### Requirement: A run's state gives its outcome

`FlowState::outcome` SHALL return `None` for a running or cancelling run, and for an ended run the outcome its reply
carries.

#### Scenario: Each end

- **WHEN** runs end done, failed and cancelled
- **THEN** `outcome(run)` of each state equals the outcome sent to a reply route of that run

### Requirement: A step can tell that its point may have run before

`Step::may_have_run` SHALL return true when the armed `Continue` running the execution was claimed before
(`attempt > 1`) or the run's state holds `rerun`, and false otherwise. It SHALL be the same for the whole execution,
in main code and in a cleanup. Within one life of a run, it SHALL NOT be false when an earlier execution reached the
same new step and did not commit.

#### Scenario: A first run

- **WHEN** a run executes several steps without a failure
- **THEN** each closure sees false

#### Scenario: A retried step

- **WHEN** a step closure fails once with a retryable error
- **THEN** its retry sees true, and the next step sees false

#### Scenario: A lost claim

- **WHEN** a node claims the armed `Continue` and dies before its commit
- **THEN** the claim that replaces it sees true

#### Scenario: The cleanup

- **WHEN** a cleanup step closure fails once with a retryable error
- **THEN** its retry sees true
- **AND** the cleanup's first step sees false after a `Cancel`

#### Scenario: A new life of a run

- **WHEN** a run is deleted and created again under the same address, as a supervisor restart does
- **THEN** its first step sees false, as the old life left nothing to read

### Requirement: A re-arm marks the run

When a public `Continue` or `Start` re-arms a running or cancelling run that has an armed `Continue`, its turn SHALL
set `rerun`; with nothing armed it SHALL keep it. A turn that runs flow code, saves nothing and arms again SHALL set it
to what `may_have_run` returned. A turn that saves an entry, closes a wait, parks, cancels, fails the main code for
good or ends the run SHALL clear it.

#### Scenario: Recovery after a refused result

- **WHEN** a step closure runs, its result holds a NUL so the turn fails for good, and a public `Continue` then
  recovers the run
- **THEN** the state holds `rerun`, and the closure's next run sees true

#### Scenario: An operator retry

- **WHEN** an operator retries that failed `Continue`
- **THEN** the closure's next run sees true

#### Scenario: A re-arm during a sleep

- **WHEN** a public `Continue` reaches a run during a sleep
- **THEN** `rerun` stays until the step after the sleep commits, that step sees true, and the step after it sees false

#### Scenario: A parked wait

- **WHEN** a public `Continue` reaches a parked run and the reply then closes the wait
- **THEN** the step after the wait sees false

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

### Requirement: A ready-made list of flow runs

`FlowRuns` SHALL be a projection with one row per run of the flow types a host adds to it, holding its type, status,
failure, start, end, open wait, parent and labels, filtered by type and status and ordered by start.

#### Scenario: A failed run in the list

- **WHEN** a run of a named flow fails for good and the host reads `cicada.flow-runs` with `status` `failed`
- **THEN** the run's row holds its failure, its start and its end

#### Scenario: A run waiting for a reply

- **WHEN** a run is parked in an open wait `approval`
- **THEN** its row says `waiting` `approval` and status `running`

#### Scenario: A run in a sleep

- **WHEN** a run's last journal entry is a sleep, running or ended while its next step retries
- **THEN** its row's `waiting` is null

#### Scenario: Filtered by type

- **WHEN** a host reads `cicada.flow-runs` with `type` `review`, and also hosts a flow it did not add to `FlowRuns`
- **THEN** only the runs of `review` come back, and none of the other flow

#### Scenario: Newest first

- **WHEN** a host reads the rows descending
- **THEN** the newest run comes first

#### Scenario: A run that ended before the end was recorded

- **WHEN** a run ended before `endedAt` existed
- **THEN** its row's `endedAt` is null

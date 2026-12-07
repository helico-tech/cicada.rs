## ADDED Requirements

### Requirement: A flow acquires a permit with a reply route

`PermitsMsg::AcquireWithReply` SHALL act as `Acquire` with the run of its `ReplyTo<PermitNotice>` as the target, and
SHALL answer the route exactly once: `granted` with the grant number, `refused`, or `cancelled` (below). A route SHALL never get `queued`
or a `check`. A route whose run is the pool itself SHALL be refused for good.

#### Scenario: Granted at once

- **WHEN** a flow requests a permit from a pool with room and waits
- **THEN** the wait ends with a `granted` notice and its grant number

#### Scenario: Granted from the line

- **WHEN** a flow requests a permit from a full pool, and the holder releases later
- **THEN** the flow gets no reply while it waits, and then one `granted` notice

#### Scenario: The line is full

- **WHEN** a flow requests a permit and the queue holds `maxWaiting` requests
- **THEN** the wait ends with `refused` and nothing is recorded

#### Scenario: An audit

- **WHEN** an `Audit` runs while a route request holds a permit and another waits
- **THEN** neither route gets a `check`

### Requirement: A route request is checked

`PermitsMsg::acquire_with` SHALL refuse a request ID out of bounds before anything is sent. Each holder and waiting
request SHALL have exactly one of `messageType` and `replyRequest`.

#### Scenario: A bad request ID in a flow

- **WHEN** a flow calls `PermitsMsg::acquire_with` with an empty request ID
- **THEN** it gets an error, and nothing is sent to the pool

#### Scenario: A state with both targets

- **WHEN** a pool's state holds an entry with both `messageType` and `replyRequest`, or neither
- **THEN** the state does not decode

#### Scenario: State from before the change

- **WHEN** a pool's stored state has entries with `messageType` and no `replyRequest`
- **THEN** it decodes, and those requests are answered as before

### Requirement: A cancelled route request is told so

A `Cancel` that takes a route's waiting request out of the queue SHALL answer the route `cancelled` in its commit,
with the headers and the correlation id of the request. A `Cancel` of an actor request, of a holder or of an unknown
request SHALL send nothing.

#### Scenario: A cleanup withdraws

- **WHEN** a run's cleanup sends `Cancel` for its waiting request and waits on the main request
- **THEN** the wait ends with `cancelled`, and the request is never granted

#### Scenario: The grant crossed the cancel

- **WHEN** the request was granted before the cleanup's `Cancel` ran
- **THEN** the cleanup's wait ends with `granted`, and its `Release` with that grant frees the permit

### Requirement: A deleted run frees its route requests

The pool SHALL watch the run of each route request from the commit that first records it, and SHALL unwatch it once
the run holds and waits for nothing. When a watched run is deleted, and only on a `Stopped` notification the store
wrote, the pool SHALL free its route permits, take its
route requests out of the queue, and grant the next waiters, even when work the run started still runs. Actor
requests SHALL stay unwatched.

#### Scenario: A run deleted while it holds a permit

- **WHEN** a run that holds a permit is deleted and another run waits
- **THEN** the permit is freed and the waiting run is granted

#### Scenario: A run deleted while it waits

- **WHEN** a run whose request waits in the queue is deleted
- **THEN** its request leaves the queue

#### Scenario: A run that holds nothing

- **WHEN** a run releases its only permit
- **THEN** the pool unwatches it

#### Scenario: A forged Stopped

- **WHEN** a client sends the pool a `Stopped` that names a run holding a permit
- **THEN** the pool frees nothing

## MODIFIED Requirements

### Requirement: Only a Release with the current grant number frees a delivered permit

`Release` SHALL free a permit only when its request ID holds the grant number it names, and SHALL be ignored
otherwise. `Cancel` SHALL take a waiting request out of the queue and SHALL be ignored for a holder. No timeout,
failed `check` or audit SHALL free a permit. A route request's permit SHALL also be freed when its run is deleted.

#### Scenario: A stale release

- **WHEN** request `a` holds grant 7, and a `Release` of `a` with grant 3 arrives
- **THEN** the release is ignored and `a` still holds grant 7

#### Scenario: Cancel while waiting

- **WHEN** a waiting request `b` sends `Cancel`
- **THEN** `b` leaves the queue, is never granted, and the requests behind it move up

#### Scenario: Cancel of a holder

- **WHEN** a holder sends `Cancel` for its request
- **THEN** the pool still counts its permit

### Requirement: Every Acquire is answered in its commit and a repeated Acquire is idempotent

Each `Acquire` SHALL send its answer, `granted`, `queued` or `refused`, to its target in its own commit. An `Acquire`
with the request ID of a holder SHALL send `granted` again with the same grant number; one with the ID of a waiting
request SHALL send `queued` and keep its place. Both SHALL keep the target of the first `Acquire`. A request ID is
not remembered after its release. An `AcquireWithReply` SHALL follow the same rules, except that a route SHALL never
get `queued`: a repeat of a waiting route request, by either message, SHALL send nothing.

#### Scenario: A repeated acquire of a holder

- **WHEN** a holder of grant 4 sends `Acquire` again with the same request ID
- **THEN** its target gets `granted` with grant 4, and the pool holds one permit for it

#### Scenario: A repeated acquire of a waiter

- **WHEN** waiting request `b`, second in the queue, sends `Acquire` again
- **THEN** its target gets `queued`, and `b` is still second in the queue

#### Scenario: A repeated acquire of a waiting route

- **WHEN** a route request waits, and an `Acquire` or `AcquireWithReply` with its request ID arrives
- **THEN** nothing is sent, and the request keeps its place and its route

#### Scenario: An acquire with a gone target

- **WHEN** an `Acquire` names a target that does not exist
- **THEN** its commit is rejected, and the pool records no grant and no waiting request

### Requirement: An undelivered grant comes back

A notice that does not answer an `Acquire` SHALL be sent by a `Notify` the pool sends itself, in a turn of its own
that reads the state when it runs, except the `cancelled` answer of a route, which goes out in the `Cancel`'s commit.
The pool SHALL watch itself. When its own grant `Notify` fails for a holder whose `granted` notice never committed,
the pool SHALL free that permit and grant the next waiter. A failed `check` SHALL free nothing.

#### Scenario: A deleted waiter

- **WHEN** a waiting request's target is deleted, and a holder releases
- **THEN** the release commits, the deleted waiter's grant notice fails, and the pool frees that permit and makes the
  next waiter a holder

#### Scenario: A failed check

- **WHEN** a holder that got its `granted` notice is deleted, and the pool gets `Audit`
- **THEN** the `check` to that holder fails, and the pool still counts its permit

#### Scenario: A message the pool did not send itself

- **WHEN** a client sends the pool a `Notify` for a waiting request, or a `Failed` that names one of its grant
  notices
- **THEN** the pool sends no notice and frees nothing

### Requirement: Audit asks every request to check in

`Audit` SHALL send a `check` notice to every actor request in the books, holders with their grant number and waiting
requests without one, except a holder whose `granted` notice has not committed: a grant number SHALL reach a holder
only through `granted`. A route request SHALL get no `check`. It SHALL free nothing: a delivered permit SHALL come
back only by a `Release`, or for a route by the deletion of its run.

#### Scenario: An audit frees only on a release

- **WHEN** a pool with two holders gets `Audit`, and only one holder answers its `check` with `Release`
- **THEN** both holders got a `check`, and only the holder that released lost its permit

#### Scenario: A holder not yet told

- **WHEN** a holder's `granted` notice has not committed, and the pool gets `Audit`
- **THEN** that holder gets no `check`; once its `granted` notice committed, the next audit sends it one

#### Scenario: A waiter granted before its check

- **WHEN** an audit checks a waiting request, and a release grants it before its `check` runs
- **THEN** it gets its `granted` notice and no `check`

### Requirement: A grant carries the headers of its request

The permit pool SHALL store the headers of each `Acquire`, except trace context (`traceparent`, `tracestate`, `baggage`, `cicada-link-*`) and within 1 KiB, and its correlation id with its waiter and holder, and SHALL set them on its own step message for each notice of
that request, so the notice carries them through `CopyHeaders`, whatever message's turn sends it. The `cancelled`
answer of a route, sent in the `Cancel`'s commit, SHALL carry them on the answer itself.

#### Scenario: A grant sent in another session's release

- **WHEN** session A holds the only permit, session B waits with the header `work-id=b`, and A's `Release` with
  `work-id=a` frees the permit on a node with `CopyHeaders::new(["work-id"])`
- **THEN** B's `Granted` notice carries `work-id=b` and the correlation id of B's `Acquire`

#### Scenario: A cancelled route

- **WHEN** a route request with `work-id=b` waits, and an operator's `Cancel` with `work-id=x` takes it out
- **THEN** the `cancelled` answer carries `work-id=b` and the correlation id of the request

#### Scenario: State from before the change

- **WHEN** a pool's stored state has waiters without headers
- **THEN** it decodes, and their notices carry the headers of the turn that sends them, as before

#### Scenario: Trace context is not kept

- **WHEN** B's `Acquire` carries `work-id=b` and a `traceparent`, and A's `Release` grants B
- **THEN** B's notice carries `work-id=b` and the trace context of the turn that sent it, not the stored one

#### Scenario: A request without the header

- **WHEN** B's `Acquire` carries no `work-id`, and A's `Release` with `work-id=a` grants B
- **THEN** B's notice carries `work-id=a`: the known limit

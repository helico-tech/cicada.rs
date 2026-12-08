# permit-pool Specification

## Purpose
The ready-made permit pool `cicada.permits` caps how many requests hold a permit at once, queues the rest in order,
and fences each grant with a number that only goes up, so a stale release never frees a newer grant (ADR 0058).

## Requirements

### Requirement: A permit pool under a fixed type name

`cicada-actors` SHALL provide a permit pool, `cicada.permits/<pool>`, hosted by `PermitsActor` without settings. Its
state SHALL hold the capacity and the queue bound, each 0 through 1,000 and given at the create, the holders with
their grant numbers, the waiting requests in FIFO order, and the next grant number. Its contract SHALL match
`docs/reference/contracts/cicada.permits.json`.

#### Scenario: A pool from its create

- **WHEN** a pool is created with capacity 2 and queue bound 10
- **THEN** its state holds capacity 2, queue bound 10, no holders, no waiting requests and next grant number 1

#### Scenario: A state out of bounds

- **WHEN** a pool state with capacity 1,001, a request ID held twice, more waiting requests than its queue bound, or
  a next grant number of 0 is decoded
- **THEN** the decoder refuses it with the reason

### Requirement: Acquire grants one permit in FIFO order with a fenced number

`Acquire` SHALL ask one permit for a request ID and name the target and message type of its notices. With room it
SHALL grant at once; otherwise the request SHALL wait in FIFO order. After every message the pool SHALL make the head
of the queue a holder while fewer hold than the capacity, in the commit that made room. Each grant SHALL take the next
grant number, which only goes up, and its `granted` notice SHALL carry it.

#### Scenario: FIFO order

- **WHEN** a pool of capacity 1 holds a grant and requests `a`, `b` and `c` wait in that order, and the holder releases
- **THEN** the commit of the release makes `a` a holder with the next grant number, a later turn of the pool sends `a`
  its `granted` notice, and `b` and `c` keep waiting in that order

#### Scenario: Grant numbers only go up

- **WHEN** request `a` is granted and released, and then request `b` is granted
- **THEN** the grant number of `b` is higher than that of `a`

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

### Requirement: A full queue refuses an Acquire

When the pool has no room and the queue holds its bound, an `Acquire` of a new request SHALL send a `refused` notice
to its target and record nothing.

#### Scenario: A full queue

- **WHEN** a pool of capacity 1 and queue bound 1 is full and one request waits, and request `x` asks
- **THEN** the target of `x` gets `refused`, and the state does not change

### Requirement: Bad input is refused for good

A message with a field out of bounds SHALL be refused for good and leave the state unchanged: a capacity above 1,000,
a request ID that is empty, longer than 200 characters or holds a NUL, and a target or message type that the send
refuses.

#### Scenario: A resize above the bound

- **WHEN** a pool of capacity 2 gets `Resize` with capacity 1,001
- **THEN** the message is refused for good and the capacity stays 2

#### Scenario: A bad request ID

- **WHEN** a pool gets `Acquire` with a request ID of 201 characters
- **THEN** the message is refused for good, no notice is sent, and the state does not change

#### Scenario: A message type the target does not take

- **WHEN** a full pool gets `Acquire` whose message type the target's type does not take
- **THEN** the message is refused for good and the request does not join the queue

#### Scenario: A bad request ID in a release

- **WHEN** a pool gets `Release` with an empty request ID
- **THEN** the message is refused for good and the state does not change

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

### Requirement: Resize changes the capacity and revokes nothing

`Resize` SHALL set the capacity. A growth SHALL make the head of the queue holders in its commit. A shrink SHALL leave
every holder its permit; new grants SHALL wait until fewer hold than the new capacity.

#### Scenario: A resize up

- **WHEN** a full pool of capacity 1 with two waiting requests is resized to 3
- **THEN** the commit of the resize makes both waiting requests holders, and later turns of the pool send each its
  `granted` notice

#### Scenario: A resize down

- **WHEN** a pool of capacity 3 with three holders is resized to 1, and one holder releases
- **THEN** the other two keep their permits until they release, and no waiting request is granted after that release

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

### Requirement: A permit pool can be ensured

`Permits::ensure` SHALL create the pool with the given state, or, when it exists, send it `Resize` with the state's
capacity, and SHALL return true only when it created the pool. The resize SHALL follow the rule of `Resize`: a shrink
revokes nothing, and each call resets the capacity, also one an operator set. An existing pool SHALL keep the queue
bound it was created with. A refused create or send SHALL be the error of the call.

#### Scenario: A new pool

- **WHEN** `ensure` runs for a pool that does not exist
- **THEN** it returns true, and the pool has the given capacity and queue bound

#### Scenario: A lower capacity

- **WHEN** `ensure` runs with capacity 2 for a pool of capacity 4 with four holders and a waiting request
- **THEN** it returns false, the capacity is 2, the four holders keep their permits, and the waiting request is granted
  only once fewer than 2 hold

#### Scenario: A pause by an operator

- **WHEN** an operator paused a pool of capacity 4 with `Resize` to 0, and a node starts and runs `ensure` with
  capacity 4
- **THEN** the pool's capacity is 4 again

#### Scenario: Another queue bound

- **WHEN** `ensure` runs with `maxWaiting` 10 for a pool created with 100
- **THEN** the pool keeps `maxWaiting` 100

#### Scenario: Two nodes at once

- **WHEN** two calls of `ensure` with the same state run at once for a pool that does not exist
- **THEN** exactly one returns true, and the pool has that state

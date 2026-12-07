## ADDED Requirements

### Requirement: A flow asks for a place with a reply route

`PlacementMsg::AskWithReply` SHALL act as `Ask` with the run of its `ReplyTo<PlacementAnswer>` as the target, and SHALL
answer the route exactly once: `granted` with the grant number and the node, `refused` with the reason, `cancelled`, or
`gone` before it was told of its grant (below). A route
SHALL never get `queued`, and a repeat of a waiting route ask SHALL send nothing. A route whose run is the pool itself
SHALL be refused for good.

#### Scenario: Granted at once

- **WHEN** a flow asks for a place that a live node has free and waits
- **THEN** the wait ends with a `granted` answer, its grant number and its node

#### Scenario: Granted from the line

- **WHEN** a flow asks for a place while every node with its needs is full, and a holder releases later
- **THEN** the flow gets no reply while it waits, and then one `granted` answer

#### Scenario: Refused

- **WHEN** a flow asks for a place that no node of the pool has the needs for
- **THEN** the wait ends with `refused` and the reason `noNode`

### Requirement: A route ask is checked

`PlacementMsg::ask_with` SHALL refuse a holder ID or needs out of bounds before anything is sent. Each holder and
waiting ask SHALL have exactly one of `messageType` and `replyRequest`.

#### Scenario: Bad needs in a flow

- **WHEN** a flow calls `PlacementMsg::ask_with` with 33 needs
- **THEN** it gets an error, and nothing is sent to the pool

#### Scenario: A state with both targets

- **WHEN** a pool's state holds an entry with both `messageType` and `replyRequest`, or neither
- **THEN** the state does not decode

#### Scenario: State from before the change

- **WHEN** a pool's stored state has entries with `messageType` and no `replyRequest`
- **THEN** it decodes, and those asks are answered as before

### Requirement: A cancelled route ask is told so

A `Cancel` that takes a route's waiting ask out of the line SHALL answer the route `cancelled` in its commit, with the
headers and the correlation id of the ask. A `Cancel` of an actor ask, of a holder or of an unknown holder SHALL send
nothing.

#### Scenario: A cleanup withdraws

- **WHEN** a run's cleanup sends `Cancel` for its waiting ask and waits on the main request
- **THEN** the wait ends with `cancelled`, and the ask is never granted

#### Scenario: The grant crossed the cancel

- **WHEN** the ask was granted before the cleanup's `Cancel` ran
- **THEN** the cleanup's wait ends with `granted`, and its `Release` with that grant frees the place

## MODIFIED Requirements

### Requirement: A silent node can be declared gone

`Gone` SHALL be refused for a live or unknown node, and for a silent node SHALL remove it, free its places, and send
each of its actor holders, and each route holder not yet told of its grant, one answer of kind `gone` with its grant,
each in a turn of its own. A route holder told of its grant SHALL get no `gone` answer: its run took its one reply.

#### Scenario: A machine that will not come back

- **WHEN** a node whose status is `silent`, with two holders, is declared gone
- **THEN** both holders get one `gone` answer, the node is removed, and a later release of those grants frees nothing

#### Scenario: A gone node with a route holder

- **WHEN** a silent node with one route holder and one actor holder is declared gone
- **THEN** both places are freed, the actor holder gets `gone`, and the run gets no reply

#### Scenario: Gone before the route was told

- **WHEN** a route ask granted from the line has not been told yet, and its node is declared gone
- **THEN** its place is freed and its run gets `gone` as its one answer

#### Scenario: Gone for a live node

- **WHEN** an operator sends `Gone` for a node whose status is `live`
- **THEN** it is refused and nothing changes

#### Scenario: An unknown node

- **WHEN** an operator sends `Drain`, `Undrain` or `Gone` for a node the pool does not know
- **THEN** each is refused for good and nothing changes

#### Scenario: A TellGone from someone else

- **WHEN** an actor other than the pool sends a `TellGone`
- **THEN** it is refused for good and nothing changes

#### Scenario: One holder's target is gone

- **WHEN** a silent node with three holders is declared gone and one holder's target was deleted
- **THEN** the other two holders still get their `gone` answer

### Requirement: A placement answer carries the headers of its ask

The placement pool SHALL store the headers of each `Ask`, except trace context (`traceparent`, `tracestate`, `baggage`, `cicada-link-*`) and within 1 KiB, and its correlation id with its waiter and holder, and SHALL set them on its own step message for each answer of
that ask, `Gone` included, so the answer carries them through `CopyHeaders`, whatever message's turn sends it. The
`cancelled` answer of a route, sent in the `Cancel`'s commit, SHALL carry them on the answer itself.

#### Scenario: A grant sent after another holder's release

- **WHEN** an ask with `work-id=b` waits, and another holder's `Release` with `work-id=a` lets it be granted
- **THEN** the `Granted` answer carries `work-id=b` and the correlation id of the ask

#### Scenario: A cancelled route

- **WHEN** a route ask with `work-id=b` waits, and an operator's `Cancel` with `work-id=x` takes it out
- **THEN** the `cancelled` answer carries `work-id=b` and the correlation id of the ask

#### Scenario: Gone from an operator

- **WHEN** an operator declares a node gone, and two holders on it asked with `work-id=x` and `work-id=y`
- **THEN** each holder's `Gone` answer carries its own work id

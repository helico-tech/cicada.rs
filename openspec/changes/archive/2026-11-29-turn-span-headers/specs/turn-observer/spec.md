## ADDED Requirements

### Requirement: An observer can set the span a turn's handler runs in

`TurnStart` SHALL have `set_span(span)`. The node and the HTTP worker SHALL run the turn's handler inside the span set
for that turn, so every `tracing` event the handler or code it awaits emits is inside it. A later `set_span` SHALL
replace an earlier one, also one set by another observer. A `turn_started` that panics SHALL set no span. The span
SHALL be dropped when the handler returns or times out. A turn without a span set SHALL run as before.

#### Scenario: A work id on the handler's log lines

- **WHEN** an observer sets the span `turn` with the field `work_id` from the message's `work-id` header, and the
  handler logs an event
- **THEN** the event is inside that span, with `work_id` equal to the header's value, on a node and on an HTTP worker

#### Scenario: Two observers set a span

- **WHEN** two observers each set a span with a field of their own
- **THEN** the handler's events are inside the span of the observer added last, and not inside the other

#### Scenario: No span set

- **WHEN** no observer sets a span
- **THEN** the handler's events are inside no span made by the node

#### Scenario: An observer panics after setting a span

- **WHEN** a first observer sets a span, and a second sets another span and then panics in `turn_started`
- **THEN** the handler's events are inside the first observer's span

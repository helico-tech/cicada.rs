## ADDED Requirements

### Requirement: A grant carries the headers of its request

The permit pool SHALL store the headers of each `Acquire`, except trace context (`traceparent`, `tracestate`, `baggage`, `cicada-link-*`) and within 1 KiB, and its correlation id with its waiter and holder, and SHALL set them on its own step message for each notice of
that request, so the notice carries them through `CopyHeaders`, whatever message's turn sends it.

#### Scenario: A grant sent in another session's release

- **WHEN** session A holds the only permit, session B waits with the header `work-id=b`, and A's `Release` with
  `work-id=a` frees the permit on a node with `CopyHeaders::new(["work-id"])`
- **THEN** B's `Granted` notice carries `work-id=b` and the correlation id of B's `Acquire`

#### Scenario: State from before the change

- **WHEN** a pool's stored state has waiters without headers
- **THEN** it decodes, and their notices carry the headers of the turn that sends them, as before

#### Scenario: Trace context is not kept

- **WHEN** B's `Acquire` carries `work-id=b` and a `traceparent`, and A's `Release` grants B
- **THEN** B's notice carries `work-id=b` and the trace context of the turn that sent it, not the stored one

#### Scenario: A request without the header

- **WHEN** B's `Acquire` carries no `work-id`, and A's `Release` with `work-id=a` grants B
- **THEN** B's notice carries `work-id=a`: the known limit

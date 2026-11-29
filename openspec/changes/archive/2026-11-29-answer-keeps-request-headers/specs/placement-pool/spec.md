## ADDED Requirements

### Requirement: A placement answer carries the headers of its ask

The placement pool SHALL store the headers of each `Ask`, except trace context (`traceparent`, `tracestate`, `baggage`, `cicada-link-*`) and within 1 KiB, and its correlation id with its waiter and holder, and SHALL set them on its own step message for each answer of
that ask, `Gone` included, so the answer carries them through `CopyHeaders`, whatever message's turn sends it.

#### Scenario: A grant sent after another holder's release

- **WHEN** an ask with `work-id=b` waits, and another holder's `Release` with `work-id=a` lets it be granted
- **THEN** the `Granted` answer carries `work-id=b` and the correlation id of the ask

#### Scenario: Gone from an operator

- **WHEN** an operator declares a node gone, and two holders on it asked with `work-id=x` and `work-id=y`
- **THEN** each holder's `Gone` answer carries its own work id

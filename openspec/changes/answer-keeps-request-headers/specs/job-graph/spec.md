## ADDED Requirements

### Requirement: A run's sends carry the headers of the Start that began it

A job graph run SHALL store the headers of its first `Start`, except trace context (`traceparent`, `tracestate`, `baggage`, `cicada-link-*`) and within 1 KiB, and its correlation id, and SHALL set them on its own step messages, so every `JobStart`, `JobCancel` and its
`JobGraphEnd` carry them through `CopyHeaders`, whatever message's turn sends them. A `JobGraphEnd` sent in the turn of
an outside `Report` SHALL get them directly.

#### Scenario: A job dispatched in another job's result

- **WHEN** a run started with `work-id=r` dispatches job B in the turn of job A's `Result`, which carries `work-id=w`
- **THEN** B's `JobStart` carries `work-id=r` and the run's correlation id

#### Scenario: The report after an operator's cancel

- **WHEN** an operator cancels a run started with `work-id=r`
- **THEN** its `JobGraphEnd` carries `work-id=r`

#### Scenario: An outside report

- **WHEN** a run started with `work-id=r` ends through a `Report` that another actor sends with `work-id=o`
- **THEN** its `JobGraphEnd` carries `work-id=r`

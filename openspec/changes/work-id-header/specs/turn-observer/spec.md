## ADDED Requirements

### Requirement: CopyHeaders carries chosen headers to every send of a turn

`CopyHeaders` SHALL be a `TurnObserver` that adds each of its named headers present on the turn's message to every send
of the turn, timers included, under the ordinary header rules: a send's own value wins, and a refused header is left
out with a warning. `CopyHeaders::new` SHALL refuse a name that the header limits refuse.

#### Scenario: A work id through a timer

- **WHEN** a node observes with `CopyHeaders::new(["work-id"])`, and a turn whose message has `work-id: jira:ABC-123`
  sends a message and a timer
- **THEN** both carry `work-id: jira:ABC-123`, and the timer's turn passes it on to its own sends

#### Scenario: A send that sets the header

- **WHEN** a send of that turn sets `work-id: other` itself
- **THEN** it keeps `other`

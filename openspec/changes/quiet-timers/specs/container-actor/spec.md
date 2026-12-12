## ADDED Requirements

### Requirement: The container actor's poll leaves no outcome when done

The container actor SHALL send its `Poll` with `Retention::REMOVE_ON_DONE`.

#### Scenario: A poll

- **WHEN** a container actor's `Poll` ends `done`
- **THEN** the container actor's outcomes do not list it, and its end is listed when the container ends

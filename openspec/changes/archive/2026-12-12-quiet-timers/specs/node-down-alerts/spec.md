## ADDED Requirements

### Requirement: The node-down monitor's poll leaves no outcome when done

The node-down monitor SHALL send its `Poll` with `Retention::REMOVE_ON_DONE`.

#### Scenario: A poll

- **WHEN** the node-down monitor's `Poll` ends `done`
- **THEN** the monitor's outcomes do not list it

## ADDED Requirements

### Requirement: The pool's checks and offers leave no outcome when done

The placement pool SHALL send its `Check`, and each node's member task its `Offer`, with `Retention::REMOVE_ON_DONE`.

#### Scenario: Checks and offers

- **WHEN** a pool's `Check` and a node's `Offer` end `done`
- **THEN** the pool's outcomes list neither, and the armed `Check` in its mailbox carries the retention

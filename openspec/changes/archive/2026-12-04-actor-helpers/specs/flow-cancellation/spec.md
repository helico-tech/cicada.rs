## ADDED Requirements

### Requirement: A cleanup knows why it runs

`Cleanup::failure` SHALL return the run's failure reason when the main code failed for good, and `None` when the run
was cancelled.

#### Scenario: Cancelled or failed

- **WHEN** a run is cancelled, and another run's main code fails for good with `boom`
- **THEN** the first cleanup's `failure()` is `None`, and the second's is `Some("boom")`

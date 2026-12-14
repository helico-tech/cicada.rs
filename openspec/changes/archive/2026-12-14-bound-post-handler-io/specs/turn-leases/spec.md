## ADDED Requirements

### Requirement: The executor bounds post-handler registry reads

The Rust executor SHALL bound pending buffered-create lookups and their retries together by one
confirmed TTL from the start of validation. While the lease is live an exhausted read SHALL
fail the returned turn without effects or a handler retry.

#### Scenario: Lookups consume one budget

- **WHEN** a first lookup uses part of the window and a later lookup stalls despite healthy renewals
- **THEN** the executor stops waiting within the original window and reports a nonretryable node failure

#### Scenario: Backoff consumes the rest of the window

- **WHEN** a read fails and its next retry would start at or beyond the deadline
- **THEN** the executor keeps the last error and sends no further read

### Requirement: The local executor bounds commit waits

The node SHALL bound local commit attempts, backoff and any definite rejection's fallback together
by one TTL from commit start. An unanswered commit at timeout SHALL end the wait without releasing
the lease, issuing a substitute failure, or reporting completion to observers.

#### Scenario: A write remains pending

- **WHEN** a commit stalls while renewals still succeed
- **THEN** the node abandons the turn at its fixed budget and stops renewing
- **AND** if the write never lands another node can recover the message after expiry

#### Scenario: A commit applied but its answer stalls

- **WHEN** the store applies a commit and its reply is still pending at timeout
- **THEN** dispatch is woken for possible effects and the single committed outcome stands

#### Scenario: A rejection leaves little time

- **WHEN** the store rejects the original request near the deadline and the failure commit stalls
- **THEN** the node abandons that wait at the original deadline without another attempt

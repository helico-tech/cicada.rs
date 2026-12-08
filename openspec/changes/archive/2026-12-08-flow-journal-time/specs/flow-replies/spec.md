## MODIFIED Requirements

### Requirement: Reply and timeout races follow actual mailbox handling order

A deadline SHALL be the earliest time timeout may be selected, not a reply acceptance cutoff. Reply turns SHALL
close eligible open waits when enough replies are present, deciding without the clock; they only record their claim
time as the wait's `at` (ADR 0093). Mailbox ordering SHALL remain (deliverAt,seq). Once a choice commits it SHALL NOT
change; later replies for a closed wait SHALL be ignored before value checks. Timeout SHALL NOT cancel target work or
perform cleanup.

#### Scenario: Equal delivery times

- **WHEN** an eligible reply that makes the wait sufficient and the armed timer have the same deliverAt
- **THEN** the lower seq is handled first and its successful decision wins
- **AND** both sequence orders are supported without introducing a separate race rule

#### Scenario: Reply after deadline with no timer

- **WHEN** a timer was purged or cancelled and an eligible reply making the wait sufficient is handled after until while the wait remains open
- **THEN** received commits and arms now using that reply's correlation
- **AND** the wait's `at` is the reply turn's claim time, after its `until`

#### Scenario: Late reply after timeout

- **WHEN** timedOut was committed and a reply arrives, including one exceeding the reply depth bound
- **THEN** it is ignored without state/version changes and the target's ongoing work is unaffected

#### Scenario: Later failure cannot change the branch

- **WHEN** timeout commits, a following step fails transiently, and a late reply arrives before retry
- **THEN** retry still returns TimedOut and does not reissue the request

#### Scenario: Delayed commit and pause

- **WHEN** a commit clamps a past At(until) or a pause postpones execution
- **THEN** the saved deadline is unchanged and actual mailbox handling still decides
- **AND** no hard real-time response cutoff or timeout completion time is promised

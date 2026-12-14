## ADDED Requirements

### Requirement: Node shutdown survives a dropped waiter

Once a started node enters Stopping, it SHALL finish its shutdown independently of the callers waiting
for it while the runtime runs. Each stop caller SHALL wait for the same cleanup under the first grace period.

#### Scenario: Another stop arrives during the first grace period

- **WHEN** a caller drops its stop future during the grace period and another requests zero grace
- **THEN** the second caller waits for the first drain and returns with the node Stopped

#### Scenario: No caller remains

- **WHEN** the only waiter drops after shutdown starts and the store accepts removal of its unique node ID
- **THEN** the node finishes draining, stops its projection runners and heartbeat and removes its row
- **AND** the row stays absent past the next heartbeat interval

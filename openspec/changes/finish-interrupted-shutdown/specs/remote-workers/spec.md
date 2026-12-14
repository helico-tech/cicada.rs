## ADDED Requirements

### Requirement: Worker shutdown survives a dropped waiter

A Worker that has entered Stopping SHALL finish its drain while the runtime runs even if every stop
waiter leaves. All stop callers SHALL wait for the same completion under the first grace period.

#### Scenario: A manual batch is in progress

- **WHEN** the only caller drops its stop future while an unstarted worker drains a manual batch
- **THEN** the worker reaches Stopped and a later stop returns without restarting the drain

#### Scenario: Multiple waiters during shutdown

- **WHEN** a second caller requests a shorter grace period and the first caller goes away
- **THEN** the second waits for the original drain and stopped reports the same result to every waiter

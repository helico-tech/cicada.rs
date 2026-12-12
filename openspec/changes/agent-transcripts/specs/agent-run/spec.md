## ADDED Requirements

### Requirement: A run's transcript can be read while it works and after

`AgentRuns` SHALL give an archiver that keeps every stdout line of its agent containers but `delta` events in the
output store, a follower that sends each event line on the run's node to a live hub, and a reader that gives a run's
event lines from a `seq` on, from the store and then the hub, each `seq` once.

#### Scenario: Live on the run's node

- **WHEN** a viewer reads a running run's transcript on its node and the agent writes an event
- **THEN** the viewer gets the event line from the hub before the archiver's next round

#### Scenario: Late viewer

- **WHEN** a viewer reads a run's transcript from `seq` 1 after the run ended
- **THEN** it gets every stored event line in `seq` order, without `delta` events, and the stream ends

#### Scenario: Overlap

- **WHEN** the store and the hub both hold `seq` 5
- **THEN** the reader gives `seq` 5 once

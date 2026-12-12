## ADDED Requirements

### Requirement: A run's transcript can be read while it works and after

`AgentRuns` SHALL store every stdout line of its agent containers but `delta` events, through the container actor and
its archiver, and SHALL give a reader of a run's event lines from a `seq` on, each `seq` once and in order: from
`/out/transcript.jsonl` once the run has ended, else from the store and then, on the run's node, from a follow of the
container from the store's cursor, or elsewhere from the store again until the run ends.

#### Scenario: Live on the run's node

- **WHEN** a viewer reads a running run's transcript on its node and the agent writes an event
- **THEN** the viewer gets the event line from the follow before the archiver's next round, and no line between the
  store and the follow is lost

#### Scenario: Late viewer

- **WHEN** a viewer reads a run's transcript from `seq` 1 after the run ended
- **THEN** it gets every event of `/out/transcript.jsonl` in `seq` order, whole and without `delta`, and the stream
  ends

#### Scenario: Another node

- **WHEN** a viewer reads a running run's transcript on a node that does not run it
- **THEN** it gets the stored lines, then later ones as the archiver stores them, and the stream ends after the run

#### Scenario: No delta in the store

- **WHEN** a run writes `delta` events and ends
- **THEN** the output store's log of its container holds none of them, whether or not the host runs the archiver

#### Scenario: Absent and unstarted runs

- **WHEN** a viewer reads an absent run, or a run that was refused
- **THEN** the reader answers `None` for the first and an empty stream for the second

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

#### Scenario: A host without placement

- **WHEN** a host runs agent containers without placement and a viewer reads a running run's transcript
- **THEN** the viewer follows the container, as on the run's node

#### Scenario: A container that is not running yet

- **WHEN** a viewer on the run's node reads a run whose image is still pulling or whose container is `Created`
- **THEN** the stream waits and follows the container once it runs, and does not end while the run runs

#### Scenario: A follow that ends while the container runs

- **WHEN** a follow ends and the container still runs
- **THEN** the reader follows again from its last cursor and gives each `seq` once

#### Scenario: An ended run without its transcript file

- **WHEN** a run ended without `/out/transcript.jsonl` in the store
- **THEN** the reader gives the events of the stored log, skipping a line that does not parse, and the stream ends

#### Scenario: Absent and refused runs

- **WHEN** a viewer reads an absent run, or a run that ended refused without a container
- **THEN** the reader answers `None` for the first and an empty stream for the second

#### Scenario: A run waiting for its container

- **WHEN** a viewer reads a run that waits for a permit, before its container exists
- **THEN** the stream waits, and gives the events once the container runs

#### Scenario: The container ends during a broken follow

- **WHEN** a follow stops on an error and the container's actor has ended by the time the reader looks
- **THEN** the reader gives the lines after its last `seq` from `/out/transcript.jsonl` or the stored log, and the
  stream ends without losing any

#### Scenario: Errors

- **WHEN** the store answers `Unavailable` five times in a row and then answers
- **THEN** the stream goes on; a sixth in a row, or an error of another kind, is its last item

#### Scenario: Too many viewers

- **WHEN** 33 viewers read running runs on their node at once
- **THEN** 32 follow their containers and the 33rd reads the store as on another node

#### Scenario: A log stored by an older node

- **WHEN** the stored log holds `delta` events and stderr lines
- **THEN** the reader gives neither

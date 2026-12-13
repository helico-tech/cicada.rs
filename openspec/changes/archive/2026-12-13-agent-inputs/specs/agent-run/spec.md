## ADDED Requirements

### Requirement: A run can read an earlier run's outputs

A run SHALL record itself under its outputs' key once its check resolves, and SHALL start with a stored input only when
the referenced key has the runs' prefix and that record, lists the file, and the stored inputs fit `inputBytes`; the
file SHALL be copied to `/in/<name>` before the program starts, and SHALL bring the `private` and `untrusted` marks
of the run that made it, which the trifecta rule judges with the run's own.

#### Scenario: One run feeds the next

- **WHEN** a run writes `/out/result.json` and a second run names it as the stored input `prev.json`
- **THEN** the second run's program reads the file at `/in/prev.json`

#### Scenario: Not an agent run's outputs

- **WHEN** a stored input names a key without the runs' prefix, or one without the run's record
- **THEN** the run is refused with `input.outputs` and no container is made

#### Scenario: A file that is not there

- **WHEN** a stored input names a path the key's listing does not have
- **THEN** the run is refused with `input.missing`

#### Scenario: Too large

- **WHEN** the stored inputs add up to more than the run's `inputBytes`
- **THEN** the run is refused with `input.size`

#### Scenario: Over the author's maximum

- **WHEN** a spec asks for an `inputBytes` over the author's maximum in the catalog
- **THEN** the run is refused with `limits.input`

#### Scenario: The store cannot answer

- **WHEN** the output store fails while the run checks its stored inputs or writes its record
- **THEN** the run ends `notStarted` with the reason `outputsUnavailable`

#### Scenario: The producer's marks

- **WHEN** a run with a mount marked `private` writes `/out/result.json`, and a second run whose profile is marked
  `untrusted` and `exit` names it as a stored input
- **THEN** the second run is refused with `trifecta`, naming the part `input <name>` of the stored input

#### Scenario: A record it cannot read

- **WHEN** a stored input names a key whose `/cicada/run.json` is over 64 KiB, does not parse, or has another format
- **THEN** the run is refused with `input.outputs`

#### Scenario: Marks along a chain

- **WHEN** a first run with a mount marked `private` writes a file, a second run names it as the stored input `a`
  and writes a file, and a third run names that as the stored input `b`
- **THEN** the third run's `private` mark holds the part `input b`, and the second run's record its own and `input a`

#### Scenario: No way out passes along

- **WHEN** a run whose profile is marked `exit` writes a file and a second run names it as a stored input
- **THEN** the second run gets no `exit` part from it

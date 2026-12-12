## ADDED Requirements

### Requirement: The archiver can leave lines out

A `LogArchiver` with a `keep` filter SHALL store only the lines the filter keeps, and SHALL move its cursor past the
others.

#### Scenario: A refused line

- **WHEN** a container writes three lines and the filter refuses the second
- **THEN** the store holds the first and the third, and a restarted archiver does not read the second again

## ADDED Requirements

### Requirement: A run checks its resolved tools again

A run SHALL check the servers and tools its policy resolved with the catalog's rules, the reserved name `app`
included, and SHALL refuse a bad one with `tool.invalid` before its door starts.

#### Scenario: A host's policy gives a bad server

- **WHEN** a host's own policy resolves a server named `app`, or one whose URL the door would refuse
- **THEN** the run is refused with the rule `tool.invalid` before its door starts

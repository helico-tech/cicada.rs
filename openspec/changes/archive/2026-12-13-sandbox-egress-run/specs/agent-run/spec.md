## ADDED Requirements

### Requirement: A run uses its egress profile

A Claude Code run with an egress profile SHALL give its door the profile's hosts, SHALL refuse with `egress.invalid`
a resolved profile its door would refuse, and SHALL report in its end the tunnels its door opened and the names it
refused; a `command` spec with a profile SHALL be refused with `egress.harness`.

#### Scenario: The door gets the hosts

- **WHEN** a Claude Code run's spec names a profile
- **THEN** its door's config lists the profile's hosts

#### Scenario: A command run with a profile

- **WHEN** a `command` spec names a profile
- **THEN** it is refused with the rule `egress.harness`

#### Scenario: A host's policy gives a bad profile

- **WHEN** a host's own policy resolves a profile with an entry the door refuses, or the LLM upstream's host
- **THEN** the run is refused with the rule `egress.invalid` before its door starts

#### Scenario: The end reports egress

- **WHEN** the door opened a tunnel and refused a name
- **THEN** the run's end holds one tunnel and that name's count

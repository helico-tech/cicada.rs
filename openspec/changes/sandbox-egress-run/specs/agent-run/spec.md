## ADDED Requirements

### Requirement: A run uses its egress profile

A Claude Code run with an egress profile SHALL give its door the profile's hosts and SHALL report in its end the
tunnels its door opened and the names it refused; a `command` run with a profile SHALL be refused with
`egress.harness`.

#### Scenario: The door gets the hosts

- **WHEN** a Claude Code run's spec names a profile
- **THEN** its door's config lists the profile's hosts, and its agent's run file says the run has egress

#### Scenario: A command run with a profile

- **WHEN** a `command` spec names a profile
- **THEN** the run is refused with the rule `egress.harness`

#### Scenario: The end reports egress

- **WHEN** the door opened a tunnel and refused a name
- **THEN** the run's end holds one tunnel and that name's count

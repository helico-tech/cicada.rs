## MODIFIED Requirements

### Requirement: A run uses its egress profile

A run with an egress profile, Claude Code or `command`, SHALL give its door the profile's hosts, SHALL refuse with
`egress.invalid` a resolved profile its door would refuse, and SHALL report in its end the tunnels its door opened and
the names it refused; a `command` run's door SHALL have no LLM part, and a `command` spec with a profile SHALL be
refused with `egress.door` when the policy answered without an LLM section, whose door settings its door uses.

#### Scenario: The door gets the hosts

- **WHEN** a Claude Code run's spec names a profile
- **THEN** its door's config lists the profile's hosts

#### Scenario: A command run with a profile

- **WHEN** a `command` spec names a profile and the catalog has an LLM section
- **THEN** its door starts with the profile's hosts and no LLM part, and its end has `egress` and no `llm`

#### Scenario: A command run with a profile and no LLM section

- **WHEN** a `command` spec names a profile and the policy answered without an LLM section
- **THEN** it is refused with the rule `egress.door`

#### Scenario: A command run without a profile

- **WHEN** a `command` spec names no profile
- **THEN** it has no door, as before

#### Scenario: A host's policy gives a bad profile

- **WHEN** a host's own policy resolves a profile with an entry the door refuses, or the LLM upstream's host
- **THEN** the run is refused with the rule `egress.invalid` before its door starts

#### Scenario: The end reports egress

- **WHEN** the door opened a tunnel and refused a name
- **THEN** the run's end holds one tunnel and that name's count

## ADDED Requirements

### Requirement: A run's egress profile

A spec SHALL name at most one egress profile of the catalog; the catalog SHALL refuse an unknown one with
`egress.unknown`, SHALL check each profile's hosts when it is made and refuse a profile that lists the LLM upstream's
host on any port, and SHALL give the run the profile's hosts.

#### Scenario: A known profile

- **WHEN** a spec names the profile `registries` of the catalog
- **THEN** the resolved run holds that profile's hosts

#### Scenario: An unknown profile

- **WHEN** a spec names a profile the catalog does not have
- **THEN** it is refused with the rule `egress.unknown`

#### Scenario: A bad profile

- **WHEN** a profile has no host, a host its door would refuse, or the LLM upstream's host
- **THEN** making the catalog fails with the cause

### Requirement: The trifecta rule

The catalog SHALL refuse with `trifecta`, for every author, a spec whose mounts and egress profile together bring
`private`, `untrusted` and `exit`; a mount SHALL count as `private` and a profile as `untrusted` and `exit` unless the
catalog marks them otherwise, a profile with an entry that allows private addresses SHALL count as `private` too unless
the catalog marks it otherwise, a profile SHALL always count as `exit`, and the resolved run SHALL hold the marks and
the parts that brought them.

#### Scenario: Private data and a way out

- **WHEN** a spec names a mount and a profile with their default marks
- **THEN** it is refused with the rule `trifecta`, naming the mount and the profile

#### Scenario: A mount marked public

- **WHEN** the mount is marked with no marks and the spec names it with a profile
- **THEN** the spec resolves

#### Scenario: A profile is always a way out

- **WHEN** a profile is marked with no marks and a spec names it with a private mount and a mount marked `untrusted`
- **THEN** it is refused with the rule `trifecta`, the profile counting as `exit`

#### Scenario: A profile that reaches private addresses

- **WHEN** a spec names, with no mount, a profile whose entry allows private addresses and that has its default marks
- **THEN** it is refused with the rule `trifecta`

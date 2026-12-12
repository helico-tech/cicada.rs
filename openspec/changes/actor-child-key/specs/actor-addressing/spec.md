## ADDED Requirements

### Requirement: A child key comes from the parent's address and a name

`ActorAddress::child_key(name)` SHALL return the first 60 bits of SHA-256 over the UTF-8 bytes of the address's
canonical text form, one `0x00` byte and the UTF-8 bytes of the name, as 12 characters of lower-case base32, most
significant bits first. It SHALL be pure and
infallible, and the rule SHALL never change.

#### Scenario: The same input gives the same key

- **WHEN** a turn calls `child_key("triage-3")` on its own address twice, or on two nodes, or after a restart
- **THEN** both calls return the same 12 characters of `[a-z2-7]`

#### Scenario: Other inputs give other keys

- **WHEN** `child_key` is called with another name, or on another address with the same name
- **THEN** the keys differ

#### Scenario: The fixtures hold the rule

- **WHEN** the fixture test reads the `childKeys` list of `fixtures/canonical.json`
- **THEN** `child_key` returns each case's `key` for its `address` and `child`, an empty child name and one with
  `0x00` included
- **AND** each case has a unique `name` label

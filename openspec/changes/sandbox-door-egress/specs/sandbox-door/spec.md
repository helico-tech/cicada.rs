## ADDED Requirements

### Requirement: The door's egress proxy

The door SHALL serve an HTTP `CONNECT` proxy behind the run token for the hosts its config lists, by name and port,
SHALL resolve each name itself and connect only to the addresses it checked, SHALL refuse loopback, link-local and
other special addresses always and private ones unless the host's entry allows them, and SHALL refuse plain HTTP,
counting each refusal by its rule.

#### Scenario: A listed host

- **WHEN** the agent asks `CONNECT registry.example.com:443` with the run token and the config lists that host
- **THEN** the door answers `200` and relays the connection both ways without reading it

#### Scenario: An unlisted host

- **WHEN** the agent asks a name or a port the config does not list, or an IP address
- **THEN** the door answers `403` with the rule `egressHost`, and counts the name among the refused hosts

#### Scenario: A private address

- **WHEN** a listed name resolves only to a private address and its entry does not allow private addresses
- **THEN** the door answers `403` with the rule `egressPrivate` and opens no connection

#### Scenario: No token

- **WHEN** the agent asks `CONNECT` without the run token
- **THEN** the door answers `407` with the rule `egressToken`

#### Scenario: Plain HTTP

- **WHEN** the agent sends a request in absolute form, such as `GET http://example.com/`
- **THEN** the door answers `403` with the rule `egressPlainHttp`
